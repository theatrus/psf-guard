# Project stack previews

PSF Guard can build an on-demand integration of a project's frames in the
**Stacks** view, beside **Images** and **Sequence** in the header.
This is a fast visual answer to “what does this project/channel look like so
far?”, with the grading and registration evidence kept beside the result. It
can apply cataloged calibration data, but it remains a quick-look result rather
than a final-processing workflow.

![A three-frame B-channel stack preview in the project grid](stack-preview.png)

## Build a mosaic

Choose the project's mosaic in the header, then open **Stacks** and choose
**Build stacks**. PSF Guard integrates the panels' source frames into one FITS
image per filter and exposure group. Each frame keeps its own calibration
masters. Seiza aligns frames against the panels they overlap, including small
panel overlaps and rotations between sessions.

The mosaic channel images are available to the same RGB, LRGB and narrowband
combinations as ordinary stacks. Panel coverage below the integrated stacks
shows the individual panels' existing previews. Building a mosaic does not
replace those panel stacks.

If names group the wrong pointings together, use Studio to
[stack by solved position](../studio/README.md#stack-a-mosaic).
Studio works from files. See how to
[keep rigs separate and estimate memory](../studio/README.md#keep-three-rigs-separate-on-an-irregular-field)
before stacking a large field.

### Check a partial mosaic

A filter can produce a mosaic when at least two panels contribute aligned
frames. For example, if you captured Hα on three corners of a four-panel
field, you can build the L-shaped Hα mosaic now. Open the stack card to
check which targets are missing.

- **No eligible frames** means no lights for that panel reached the stack.
  Check the filter, exposure group, grades and calibration requirements.
- **No frames joined the stack** means the panel had candidates but none
  contributed. Check the frame decisions for calibration and registration
  errors. A gap between panels can prevent alignment.

Seiza plans the canvas from a reference frame for each available panel.
It checks the stars in overlapping images and uses a 5% minimum overlap.
A target's name or header coordinates alone cannot establish a match.
If no other panel can join the anchor, the mosaic fails. Build a single
panel by selecting its target in the header.

The canvas can shrink when a panel is missing. Inspect the FITS image
and coverage before combining filters. Adding frames replans the canvas.
With Local background normalization, Seiza matches panel backgrounds across
the whole mosaic and tapers remaining smooth differences at their edges.
Other normalization modes retain their selected behavior.

Bayer drizzle is not supported for mosaics. Mosaic FITS headers describe the
expanded canvas when Seiza can preserve its WCS; the source frame's solve is
not reused for Gaia color calibration on that different grid.

See the [Heart and Soul mosaic examples](examples/heart-and-soul/README.md)
for RGB, shared-stretch/balanced SHO and HOO, RGB stars, starless output,
broadband structure, and independent RGB-star stretching.

## Build a preview

Open one project in **Stacks** and choose **Build stacks** to build
every target/channel group, or **Build** on one card to test only that
group. **Build stacks** asks the server for one build per channel, so the
header's queue lists each channel on its own, in channel order. A channel
already built for the same inputs and settings reuses its saved result; a
channel with too few frames shows as skipped. When grades, quality regrades or
**Accepted only** leave a channel with fewer than two frames, the card stops
showing the stack built before, and color composites stop offering it as a
source. A channel whose files are missing, or that has no matching
calibration, keeps its stack until the frames return.

The jobs list shows **Preparing stack build** immediately, and the button
shows **Preparing…**. Within each catalog, PSF Guard prepares requests in the
order received: it reads and scores the frames, then matches calibration data.
Each calibration file's header is read once per request, and other catalog
requests can continue during preparation.

Once preparation finishes, the panel and jobs list show the individual
channel builds. If a matching build is already queued, running or complete,
PSF Guard uses that build. A preparation failure shows the reason. You can
stop preparation before channel builds are queued. A build still being
prepared survives a server restart: it comes back in its place in the queue
and is prepared again (see [After a restart](#after-a-restart)).

Each channel uses the other channels' reference frames to determine pier-side
orientation when its own reference is unsolved. **Build** on a channel card
uses the same input set and cache as a full-set build. Once a result exists,
**Rebuild current set** and the card’s **Rebuild** button force a new build. Rebuilding
one channel replaces only that channel's saved result.

While a channel stacks, its card shows a **Live stack** preview and the number
of accepted frames in that image. PSF Guard refreshes it about every five seconds
between batches, then keeps the latest image visible during final rejection.
Slow frames can delay an update. The live image uses an automatic stretch and
the reference frame's orientation; final processing and orientation follow when
the build finishes.

Once the live image is available, it replaces the waiting placeholder. The
progress bar stays below the image throughout the build.

On a rebuild, **Inspect completed stack** and **Download completed linear FITS**
still open the previous completed result. Live images are temporary displays;
they cannot be used for color composition, processing, or FITS downloads. When
the build completes, its finished preview replaces the live image. Stopping a
rebuild restores the previous preview.

- Every frame of the project, or of the target chosen in the header, is the
  input.
- To stack a hand-picked set, select two or more images in **Images** and
  press **Stack selected**: Stacks opens with that set, and **Stack every
  image instead** goes back to the whole project.
- The server always separates inputs by exact catalog target and
  filter/channel. It never combines different targets or filters.
- **Accepted only** removes Pending frames. By default both Accepted and usable
  Pending frames are eligible.

### Separate exposure lengths

**Separate exposure groups**, at the top of **Stacks** and in **Images**, keeps short exposures
apart from substantially longer ones. It is on by default: normalization
matches each frame's noise, not its signal, so a 120 s frame stacked with
300 s frames carries well under half their signal and dims the result. Turn
it off to mix them; the choice is saved for that
project in this database, and a project that never chose follows the default.
It does not change Target Scheduler templates or exposure plans.

PSF Guard uses each image's recorded exposure, not the template's current
default. Within each exact target and filter, it sorts known exposure lengths
and starts a new group when an exposure is at least twice the shortest one in
the current group. Small timing differences remain together, and intermediate
lengths cannot bridge a short group into a long one. For example, 10, 10.1, and
19 seconds share a group; 30 seconds and 300 seconds each start another.
Missing, zero, negative, or invalid exposure values form **Unknown exposure**.

Groups are calculated from the complete project catalog, before status, date,
target, or selection filters. Grid headings and stack cards show the exposure
length or range. Each group has its own calibration override, latest result,
and resume checkpoint. Changing the setting, or adding an exposure that changes
group membership, prevents incompatible remembered stacks from being reused.

Color previews offer separate RGB, LRGB, and narrowband cards for matching
exposure bands. For example, 30-second and 300-second RGB inputs produce two
cards, each ready to build without selecting its channels by hand. A band
without every required channel stays visible but disabled, and says which
roles are missing. Different exposure combinations retain separate color previews;
rebuilding one does not replace another. **Custom combination** exposes manual
source selection for deliberately mixed exposures or ambiguous channels. This
is not automatic HDR blending or saturated-pixel replacement.

Sequence grading already compares matching capture profiles, including exposure
length. This setting changes presentation and stacking boundaries, not those
grading cohorts or existing grades.

The build runs in the background and the panel polls its status. Different
target/channel groups are processed sequentially. Only one stacking job runs
in the PSF Guard process at a time, even when the server hosts multiple
databases, so full-frame accumulator buffers cannot multiply unexpectedly.
Cards are capped at two columns on wide displays so the inspection preview does
not become excessively wide.

### Lights from several telescopes

When a target's lights in one database come from more than one telescope or
camera, PSF Guard stacks each telescope's lights on their own and fuses those
stacks into one for each filter. The telescopes can have different cameras and
pixel scales. Each stack counts for more the sharper and cleaner it is, and in
a mosaic also in the panels where it has more frames.

Fusing plate solves each telescope's stack, so it needs the star catalog.
Install it under **Settings › Storage & backups › Reference catalogs**.
Without the catalog, or when a stack cannot be plate solved or fused, PSF
Guard stacks all of the lights together, and the card explains why.

Open **Fused from 2 telescopes' stacks** on the card to see each telescope's
share, frames, exposure and star width. Click **FITS** beside a telescope to
download its own stack.

To change how these lights are combined, open **Settings › Processing ›
Stacking** and go to **Several telescopes**:

- **Lights from several telescopes** is **Fuse** by default. Choose **Stack
  together** to make one stack from all of the lights. Lights whose frames are
  another size than the reference frame's are then left out.
- **Sky in the picture** sets how much sky the fused stacks cover: the frame
  of the telescope with the finest pixels, or all the sky any telescope
  shows. All of a target's filters share the same canvas. A mosaic always
  covers all of its panels.

A change applies to the next build, automatic refreshes included.

How PSF Guard sorts the lights:

- It reads the telescope, camera, focal length and frame size from each
  light's header. Two names with the same camera and nearly the same focal
  length count as one telescope.
- A telescope with only one light of a filter joins the telescope with the
  most.
- In a mosaic, one telescope's panels that overlap make one stack. Panels
  that do not touch, as when they were divided between telescopes, make a
  stack for each group.
- With **Separate exposure groups** on, telescopes that used substantially
  different exposure lengths get separate cards and are not fused. Turn it
  off to fuse them.
- A target marked as a comet is stacked together, because its two stacks must
  line up frame for frame.

A fused stack has no depth chart. To fuse telescopes in different databases,
use a [fused project](#fuse-projects-of-several-rigs).

### Fuse projects of several rigs

A **fused project** combines projects of two or more databases that show the
same sky. It has one stack for each filter, made from the rigs' own stacks. The
rigs' databases do not change: their frames, grades, plans and stacks stay
where they are.

Before you start, build the stacks on each rig's Stacks page, and install the
star catalog under **Settings › Storage & backups › Reference catalogs**.

1. Open one rig's project and go to **Stacks**.
2. Click **Fuse with other rigs**. The button is there when another project
   has the same Target Scheduler project or a target within 1° of this
   project's. A project that is already fused has a link to its fused project
   there instead; to add another rig, open it and click **Edit › Change rigs**.
3. Choose the projects to fuse with it, then click **Match targets**.
4. Check that each row has the targets that show the same sky, and change any
   that do not match. When the targets are the panels of one mosaic, select
   **One mosaic** to join them into one stack for each filter.
5. Choose the **Sky to cover**: the frame of one telescope, or all the sky any
   telescope shows.
6. Click **Create and fuse**.

The fused project's page opens and shows the progress. Click **Stop** to stop
the work; the stacks that are finished stay.

#### Fuse a plan's rigs

When several rigs shoot a plan, you can fuse their projects from the plan:

1. Open the plan and go to **Rigs**.
2. Click **Fuse these rigs…**. The button is there when two or more of the
   plan's rigs have frames and no fused project uses them yet.
3. Check the rows as above. When the plan has several panels, **One mosaic**
   is already selected.
4. Click **Create and fuse**.

The **Rigs** tab and the plan's summary then show the fused project and
whether it is up to date. If you add a rig or a panel to the plan later, the
**Rigs** tab lists what the fused project does not have. Click **Add to fused
project…**, check the new targets, then click **Save and fuse**. PSF Guard does
not add them for you.

To leave them out, click **Dismiss**. The tab then lists them under **Left out
on purpose**, with a button to add them after all, and the plan's summary shows
the fused project's state again. This applies to everyone who uses the server.
A rig or panel that you add to the plan after that is listed as missing again.

#### The fused project's page

The Library lists fused projects above the other projects, and the project
picker in the header lists them too. In the Library, a project that is fused
has a **Fused** link in its row. On the page, each filter's card shows:

- the fused stack. Click it to open it at full size, or click **FITS** to
  download the linear file;
- whether it is up to date, and what changed if it is not;
- the stacks it was made from, with each rig's share, frames, exposure, star
  width and nights. The rig's name opens its own stacks, and **Lights** opens
  its frames of that filter.

Links lead back too. A rig's Stacks page shows the fused projects that use its
stacks, and a frame's **Image Information** shows the fused projects that
contain it.

#### Color pictures of a fused project

Color previews are below the fused stacks. PSF Guard composes the first one
when the stacks of enough filters are ready, as it does for a rig's own
stacks. The controls are those of any
[color preview](#color-previews-from-channel-stacks): choose a palette, a crop and a processing stack,
or build another picture. The filters of a fused project are on the same
pixels, so PSF Guard does not register them on stars. Fused stacks have no
calibration masters of their own, so their cards have no **Masters** button;
open a rig's stack from **Fused from** to see its masters.

To work on the picture in PSF Studio, click **Open in PSF Studio**, or choose
**Fused projects** in Studio's **PSF Guard** panel. Studio opens the fused
stacks and can save the picture to the server. Saved pictures are listed on the
fused project's page.

#### Keep fused stacks up to date

A fused stack goes out of date when a rig's stacks change:

- a stack is built again, or a filter gets its first stack;
- a rig goes back to a stack it built before, as when you undo a grade;
- you stop a build after some of its filters are finished;
- a filter has too few frames left, so its stack is removed.

Click **Fuse** to fuse what changed. If **Automatically refresh stack
previews** is on, PSF Guard does this itself, one minute after the rigs' last
change. It also checks every fused project when the server starts, and a rig's
fused projects when you add its database again. You always fuse a project the
first time yourself.

Click **Edit** to change the name, the sky, the targets or the rigs. Click
**Delete** to delete the fused project, its fused stacks and their color
previews. The rigs' projects, frames and stacks are kept. PSF Studio pictures
saved with the project stay on the server but are no longer listed.

If you remove a rig's database, or it cannot be opened, the fused stacks stay
and still show where they came from. They are not fused again until the database
is back, or until you click **Edit › Change rigs** and take the rig out.

#### What can be fused

- PSF Guard matches filters by what they are, so `Ha` on one rig and `H-alpha`
  on another are fused.
- Stacks from color cameras and from mono cameras are not fused together.
- Stacks that follow a comet and stacks made by WBPP are not used.
- When a filter has a stack from only one rig, that stack is placed on the
  fused project's pixels, so all of the filters line up.
- A project that holds copies of the same frames, as after a sync between two
  databases, cannot be fused with the original: its frames would count twice.
- Each project needs a Target Scheduler GUID. If one has none, open its
  database in Settings and click **Fill in GUIDs**.

Fused projects are kept in `fusion.sqlite` beside the server's registry, and
their files in the `fusion` folder of the cache. A backup includes the
database and the PSF Studio pictures. The stacks and color previews are not in
the backup, since PSF Guard can make them again from the rigs' stacks. Cleaning
up old stack previews does not delete a fused project's current stacks.

### Stacking method

**Settings → Processing → Stacking → Stacking method** sets how every stack preview on the
server integrates its frames. The default is **Recommended**, the Seiza
stacking command line's defaults. On a 98-frame M45 night these gave
sharper stars and higher SNR than WBPP. On 16 H-alpha frames of Sh2 230 in
PSF Guard they cut the sky's block-to-block variation by a third, shrank the
median star, and doubled Seiza's star-signal score over Classic. **Draft** is the same method without
the final pass. **Classic** is what PSF Guard did before the method could be
chosen. Any single choice can also be changed on its own.

The single choices from **Final pass** to **Resampling** are under
**Method details**. While a preset holds, the section is collapsed and a
line under its name shows the current choices. Click **Method details** to
open it. When the method is custom, the section is open. The browser keeps
the section as you last left it. **Drizzle**, **Drop size** and **Color
cameras** are always shown.

| Choice | Recommended | Others |
|---|---|---|
| Final pass | Reintegrate | Draft |
| Normalization | Local background | Global, Local |
| Frame weights | By noise | Equal |
| Reference frame | Chosen by Seiza | Best graded |
| Orientation group margin | 1° | 0°–5° |
| Registration | Quadratic | Affine, Similarity |
| Resampling | Lanczos-3 | Bilinear |
| Drizzle | Off | 1× to 4× |
| Drop size | Automatic | 0.5, 0.7, 0.9, 1 |
| Color cameras | Demosaic | Bayer drizzle |

- **Final pass.** Reintegrate reads every admitted frame again and
  rejects outliers against all the others. A satellite trail in the reference
  or in the first few frames, which online rejection cannot revisit, is
  removed too. Draft publishes the live stack as it stands. It is much faster,
  but such a trail can survive. A Draft checkpoint extends into a full build,
  and back, because the final pass runs after the accumulator is complete.
- **Normalization.** Local background keeps one gain per frame and per
  channel, measured from star photometry, and matches each 256-pixel tile's
  background to the reference's with a smoothed grid of offsets. Frames whose
  sky gradients differ then leave no seams at their edges. Global fits one gain
  and one offset per frame. Local fits a gain per tile too, which a tile of
  cloud or nebula can push far enough to reject the frame.
- **Frame weights.** By noise lets quieter frames count for more. Seiza measures
  each frame's noise per channel after calibration and scales it by the
  frame's gain. A frame's weight is `(reference noise / frame noise)²`, so the
  reference weighs 1 and a frame twice as noisy weighs 0.25. Weights are
  clamped to 0.05–20. Expand **Frame decisions** on a weighted card to see each
  frame's weight; hover one to see the noise it came from. Weighting does not
  blend exposure lengths: **Separate exposure groups**, on by default, keeps
  those apart.
- **Reference frame.** The reference fixes the stack's grid and, under local
  background normalization, the background every frame is matched to. Chosen
  by Seiza scores every frame on a half-resolution luminance by its brightest
  unsaturated stars against its sky noise, which poor seeing, trailing, haze
  and twilight all lower. A reference needs stars to register the other
  frames to, so Seiza considers first the frames with at least half as many
  stars as the group's best-starred frames. A frame taken through cloud or
  behind an obstruction has few stars or none and is not chosen while a
  frame with stars is there. Among the frames considered, of those within
  70% of the best score it takes the flattest sky. Scoring reads each frame
  once more before stacking. The card
  shows `Choosing a reference` while it runs. Scores are cached by source
  fingerprint, so a rebuild reads only new frames, and the same frames always
  choose the same reference. Best graded uses PSF Guard's quality grade, as
  before. A group where no frame can be scored falls back to it and says so.
- **Orientation group margin.** Seiza rejects a frame rotated more than 10°
  from the reference, allowing for a meridian flip. When frames were captured
  at more than one rotator angle, Chosen by Seiza first finds the frames that
  would keep the most others within that limit, measured from each frame's
  cached plate solve or, failing that, the WCS in its header. Seiza's score
  then chooses among those frames. A frame counts toward a group only when its
  rotation is within the limit minus the margin. The default 1° margin counts
  frames within 9°. Registration measures rotation separately from the plate
  solve, so increase the margin if it still rejects frames near the limit.
  The setting accepts 0° to 5°. The card notes when the orientation group
  decided the reference. Frames without a solve are never the reference while
  groups are compared. A changed margin marks stacks with a chosen reference
  out of date; it does not affect Best graded.
- **Registration.** Quadratic and Affine fit a polynomial through up to 2 000
  paired stars after the similarity fit. Quadratic follows a wide field's lens
  distortion, which turns against the sky after a meridian flip. A frame with
  too few paired stars keeps the similarity.
- **Resampling.** Lanczos-3 gives sharper stars and clamps the negative lobes
  where they would ring, at edges that stand above the noise. Faint sky is
  left unclamped, so frames rotated slightly against each other leave no
  cross-hatch, and the stack's noise is the sky's own. Bilinear is faster.
- **Drizzle.** After the final pass, each admitted frame's calibrated pixels,
  shrunk to drops, are carried through its recorded registration onto a grid
  1 to 4 times finer than the reference along each side, so nothing is
  interpolated. Rejection is the final pass's: a pixel rejected there leaves
  no drop. It helps when frames are dithered by several pixels and stars
  span only a few pixels. The stack's WCS is scaled to the finer grid.
  Choosing a scale sets the final pass to Reintegrate, and Draft turns the
  drizzle off. A drizzle needs at least 3 admitted frames; a north-up stack
  skips it for now. In a mosaic, each drop keeps the panel background
  matching and seam blending the final pass gave its registered pixel. The
  card notes when a drizzle was skipped.
  Changing only the drizzle reuses the live pass's checkpoint.
- **Drop size.** Each drop's side in source pixels, above 0 and at most 1.
  Smaller drops keep more resolution and need more frames, with more
  dithering, to cover every output pixel. Automatic uses Seiza's sizes: 0.9
  for mono frames and 1 for Bayer frames.
- **Color cameras.** Demosaic interpolates each color frame's missing colors
  with VNG. Bayer drizzle takes, for each registered pixel, only the nearest
  photosite in its own color, so nothing is interpolated. Each channel then
  sees a third to a quarter of the samples. It pays only when frames are
  dithered by several pixels; with little movement it lowers SNR.

Every preset keeps the drizzle and the color camera choice, except that Draft
turns the drizzle off. PSF Studio offers the same choices, with the same
labels and help, for the pictures it stacks itself: both apps read them from
`crates/shared/psf-stacking/src/stacking/method_choices.rs`, and the server sends them
to this page under `choices`.

The final pass replays PSF Guard's ledger of admitted frames with the
registration, warp, resampling, normalization and weights the live pass
recorded. Seiza 0.19's own reintegration refits each frame's background
against the mean of the best frames instead. On a 14-frame Sh2 230 night that
mean carried a corner gradient into the whole stack, a gradient the live stack
did not have, so PSF Guard keeps the live pass's backgrounds. The replay cannot
fill the photosites Bayer drizzle left empty, so a drizzle stack publishes its
live stack, which Seiza does fill, and its card says so.

A change applies to the next build, automatic refreshes included. Cards built
another way show **Out of date — stacking method changed**, and cards built
before the method could be chosen show **Out of date — built before the
stacking method could be chosen**. The whole method
enters the job id, and a resume checkpoint records it. A build whose method
accumulates differently starts over and says `Full restack: the stacking
method changed`.

In the API, a drizzle is `"drizzle": {"scale": 2, "drop_shrink": 0.7}` in the
method; leave `drop_shrink` out for Automatic, and `drizzle` out for none.

API callers may send `"method": {…}` in the build request; fields left out take
the recommended value, and a request without it uses the server's method.
The old `"weighting"` field is ignored.
`GET` and `PUT /api/settings/stacking/method` read and set the server's method.
Jobs and the latest index record `method`, and each admitted frame of a
weighted build records `integration_weight` and `noise_sigma`, one value per
channel.

### GPU stacking

Stack builds run their heaviest passes on the GPU: Metal on a Mac, Vulkan on
Linux and Direct3D 12 on Windows. Seiza runs these passes there:

- debayering a color camera's frames;
- star detection for registration;
- resampling each frame onto the reference grid;
- the live stack's running mean, with each frame's normalization;
- the final pass's rejection and integration.

Frames under about a million pixels stack on the CPU, as do computers
without a supported GPU. If a GPU pass fails, the build continues on the CPU
and Seiza logs the failure once. Every pass then stays on the CPU until PSF
Guard restarts. On an Apple M4 Max, 35 frames of 26 megapixels (mono, raw,
with the final pass) took 5–6 seconds instead of 12. Of that, the live pass
took 3.2 seconds instead of 8.2.

The GPU calculates in single precision and the CPU in double, so their stacks
differ by rounding: on those 35 frames, by 0.005 of the noise RMS. A pixel
where an outlier is rejected on one and kept on the other can differ by
several times the noise. The choice is therefore not part of the stacking
method or the job id, and changing it does not make built stacks out of
date.

**Settings → Performance → GPU** controls it for every build on the server:

- **Use the GPU** is on by default. Off keeps all stacking work on the CPU:
  the live pass, the final pass, artifact searches and the channel
  alignment of color previews.
- **Passes on the GPU** turns single passes off: **Debayering**, **Star
  detection**, **Resampling**, **Live stack** and **Final pass**.
  **Debayering** and **Resampling** cover the live pass, the final pass and
  artifact searches. **Resampling** also covers rotating a stack north up.
  **Star detection** and **Resampling** also cover the channel alignment of
  color previews.
- **Frames at once** limits how many frames the GPU works on at the same
  time, 1 to 16; default 3. The others wait without using GPU memory.
- **Log GPU timings** writes each GPU call's stages and times to the server's
  standard error. The desktop app does not show this output.
- **Restore defaults** turns **Use the GPU** and every pass on, sets
  **Frames at once** to 3 and turns **Log GPU timings** off.

A change applies to the next build, color composition or artifact search,
including automatic refreshes. A build already running keeps the choice it
started with. A refresh that adds frames to a channel's last build continues
that stack under the current choice and does not restack.

`GET` and `PUT /api/settings/stacking/gpu` read and set the choice.

### Queue builds by hand

Build buttons stay available while a build runs. **Build channel** and **Build
stacks** queue work behind the running build. Stack builds and channel-processing
runs share one worker across databases. Short color compositions can run
alongside it; see [Color previews](#color-previews-from-channel-stacks).
Each card shows its own state:
`queued` cards wait, the `running` card shows live progress, and the status
line counts the builds in the queue. The header's background jobs chip lists
the same queue in every view. **Stop** becomes **Stop all** when more than one
build is pending and stops every queued and running job; channels that already
finished keep their previews.

### Additive rebuilds resume

A finished or stopped channel build checkpoints its integration state — the
running accumulator, the online rejection statistics, and the registration
reference — beside a ledger of every frame it integrated or turned away. A
later build of the same target and channel whose frame set only grew reopens
that checkpoint and registers just the new frames. The card marks restored
work as `resumed` in its frame counter. Final transient rejection still reads
every admitted frame again using the saved registration mappings; it does not
repeat star detection or registration. Adding a night therefore avoids the
old frames' registration cost, but still needs their source files for the
completed integration.

The resumed result is exactly the stack a from-scratch build would produce;
Seiza's checkpoint round trip is bit-for-bit and validates the format version,
dimensions, configuration, and payload checksum before continuing. The
checkpoint is only reused when it is provably an ancestor of the request:
every recorded frame must still be requested with an identical source
fingerprint, and the calibration set, Accepted-only policy, scoring policy,
stacking method, stacking order, and pipeline version must match. Only the
final pass may differ. Removing a frame, regrading
one in place, changing calibration or scoring, or a Seiza upgrade that
changes stacking output rebuilds from scratch — and when a checkpoint existed but could not be extended, the
card says why (`Full restack: the scoring policy changed`), so a slow rebuild
is never a mystery. The checkpoint it could not extend is deleted as the
restack starts, rather than left beside it until the restack saves its own;
only a quality-ordered build leaves it, as described below. A stopped build checkpoints the frames it finished, so
building again continues where the stop landed instead of starting over.
Checkpoints live in the project cache and cost one full-frame state file per
target/channel.

### Seiza upgrades

A Seiza upgrade keeps completed stacks, resume checkpoints, reference scores
and calibration masters when its calculated output is unchanged. **Build
current set** reuses these results. When stacking output changes, the next
build stacks each channel again and rebuilds the masters it needs.

When an engine update changes only the display stretch, **Build current set**
or automatic refresh renders the card preview again from the saved FITS. The
card and job list show **Waiting to render preview**, then **Rendering
preview**. The channel stays ready: processing, FITS downloads, calibration
masters and source-frame searches remain available. One-shot-color stacks
refresh the same way when their color calibration is out of date.

Refreshing a card preview preserves the stack's artifact revision, applied
processing and color combinations. If you stop the refresh, the completed
stack stays ready and the next build can retry the preview. A failed refresh
keeps the old preview and explains the error on the card. It does not retry
at the same stretch output version unless you rebuild the stack.

Color combinations and WBPP previews keep their previous stretch until they
are created again. Calibration master previews can also render again after
an app update; this does not rebuild the masters.

Stack cache keys use `seiza_stacking::OUTPUT_VERSION`; stretch results and
card previews use `seiza_stretch::OUTPUT_VERSION`. Color previews also use
`seiza_compose::OUTPUT_VERSION`, the version of Seiza's color composition:
palettes, LRGB, color calibration, narrowband balance and star layers. So do
the processing-tool runs on a color picture, such as star removal for RGB
stars. A color build's prepared inputs do not: they are made before any color
composition, so a change to it leaves them in place. A one-shot-color stack's color calibration records
it too, so its stretch results and card preview are out of date when Seiza's
color calibration changes. These identify compatible output, rather than the
installed crate release. Card previews record
`preview_stretch_version`, and a new `preview_revision` lets the page load
the refreshed image without discarding the completed stack.

### Frame preparation and worker budgets

Within one channel, upcoming frames can be read, calibrated, debayered,
registered, and normalized while earlier frames are integrated. Seiza reads and
prepares frames as tasks in the group's pool, a pool of the workers the build
leased, and integrates them in source order on the calling thread, including
frame decisions, calibration-session boundaries, signal-to-noise measurements,
and checkpoints.

Every leased worker is a thread of that pool. Up to half as many frames as
workers are in preparation at once, as Seiza's command line sizes it, so one
frame's serial steps overlap another's parallel ones; the memory plan below can
lower that number. A one-worker allowance keeps the sequential path.
Calibration setup, initialization, depth measurements, checkpoints, and final
processing run on the same pool after a batch's frames are integrated; those
stages never run concurrently with preparation.
The memory plan reserves stack buffers, every session's resident masters, and
the active-master replacement peak before allowing queued frames. If even one
preparation worker cannot fit but known RAM supports the serial-processing
estimate, the build processes one frame at a time with the full compute pool
and logs the memory fallback. If serial processing cannot fit either, the build
reports that clearly.
Admission reserves 40 bytes per output sample before budgeting preparation.
Initialization, checkpoints, and final rejection have a separate 96-byte
per-sample estimate because their peaks do not overlap the preparation queue.
Both checks include the resident masters and two copies of the largest active
master set. If available RAM cannot be queried, preparation gets a bounded
1 GiB allowance, but the serial-processing peak cannot be checked.
An unknown-RAM build that cannot fit one preparation worker in that allowance
fails instead of silently starting an unbounded serial job. The intentional
one-CPU serial path applies the same allowance to its single-frame workspace.
These are reference-sized estimates, not a hard process-memory limit: larger
source frames, decoder scratch buffers, and other activity can need more RAM.
Separate channels and queued stack jobs still run one at a time.

A mosaic plans again once its canvas is known. The canvas sets the admission
and serial-peak estimates. Seiza prepares a frame at its own size and resamples
it only where it lands, so it sizes each preparation worker for one frame and
the most of the canvas that frame can cover. The frame is the largest panel
reference frame the canvas was planned from, turned to any angle, at the 4%
scale difference Seiza accepts, with no side longer than the canvas's. A large
canvas therefore still prepares several frames at once. The log line
`Stack pipeline memory replanned for the mosaic canvas` shows the canvas and
the new plan.

Logs report the configured workers, estimated memory, and for each batch the
pipeline mode, frames in preparation at once, integrated, rejected and failed
frames, and elapsed time. Final transient rejection still replays frames sequentially within the
compute pool. No extra full-frame pre-measurement pass is required.

### Cache housekeeping

Stack artifacts are content-addressed by job, so every rebuild writes a new
directory and old ones used to accumulate forever. After a build settles, and
once an hour in every database, a janitor sweeps the stack folder and deletes
what nothing references any more:

- mono and color job directories absent from every durable latest and WBPP
  index and from the in-memory job list, and cached color inputs no kept job
  points at;
- stretch and deconvolution results no processing selection uses, a week
  after they were last selected or used, so a variant you might pick again
  stays a while;
- artifact searches whose stack is gone;
- the indices of deleted projects, and with them the stacks only they listed.
  Merging a project moves its indices onto the project it merged into, so its
  stacks stay.

WBPP run folders use their own intermediate/master retention and volume limit;
see [Manage WBPP storage](WBPP.md#manage-wbpp-storage).

Both indices replace entries per identity — mono per target/channel, color
per target/kind/palette — so a job's output is durable until its input set
changes and a newer build of the same identity supersedes it. A full day of
grace on top means nothing a long build session or an open inspector still
touches is swept out from under it. An index or processing selection that
cannot be read, from a newer build or a torn write, stops the sweep of that
database, since the sweep can no longer tell which files are in use; the
server log says which file.

Resume checkpoints are replaced in place when their group's input set
changes. One that no build has written or resumed from for 30 days is
deleted, as an unused master is; the stack it led to stays. Checkpoints that
can never resume again — written by another stacking pipeline version, or
unreadable — go at once, and an orphaned half of an interrupted save after a
day.

A build belongs to the server, not to the page that started it. The header's
background jobs chip counts it for as long as any mono or color build, or
processing run, is queued or running, in every view and in every database. The chip shows only
the overall progress and a count for each kind of job, each an icon:
running, queued (in a line you can reorder), waiting (automatic work stepped
aside for yours) and needs attention. Hover, focus or click it to open the
queue. It lists the work you started under **Started by you** and the rest
under **Automatic**, each heading with its counts; in each, rows that need
you come first, then running work, then queued builds, then waiting work.
Each build shows its target and channel and how far it has got. The build
line is one line for both headings, since an automatic refresh's build can
wait ahead of yours, so a waiting build says its place in the whole line
and how many are ahead of it, as `queued · 4 · 3 ahead`. Waiting automatic work is drawn muted, since it is normal; only a row that
needs attention, such as a transfer to review, uses the warning color.
Catalog refreshes,
quality scans and WBPP runs share the same chip. Click what a row works on to
go there: a build or WBPP run opens its target's stacks, a quality scan the
target's sequence, and a catalog refresh the database's images.

The overall percent and each build's bar count frame reads: the live pass
reads each eligible frame once, and the final rejection pass reads each
admitted frame once more and then integrates it, counted as a second read, so
the bar keeps moving through the final pass instead of sitting at 100%. While
that pass runs the build's line reads, for example, `Rejecting transients ·
pass 2/2 · frame 4/14`. The final pass keeps each frame it reads in a scratch
file below the stack folder, `stack-scratch`, four bytes per sample per frame
(twelve per pixel in color), until it ends. When its disk lacks the room, or
a scratch file cannot be written, the pass reads every frame on each of three
passes instead, and the progress line counts three passes.

Builds wait in a line of their own, and the line, not the order they were
asked for, decides what runs next. In the queue, **↑** and **↓** move a
waiting build one place. The arrow-to-top button (**Move to top**) moves a task
under **Started by you** straight to the front, including past automatic tasks.
It runs next after the current task finishes. The button is disabled when the
task is already next. **×** takes a queued task out of the line, and **Stop**
ends the running build after asking once. Mono and color builds share the line,
and so do stretch, deconvolution and RC-Astro processing runs (see
[Processing runs wait in the build line](#processing-runs-wait-in-the-build-line)).
**Stop** on a running
color composition ends it at its next channel or step, and kills a running
RC-Astro tool at once; the tool steps it finished stay cached. Its row says
what it is doing, such as `H-alpha: BlurXTerminator (42%)`, and its percent
moves while a tool runs. An automatic refresh still settling after new
frames, a sync or grade changes is not listed or counted: nothing runs yet.
Once due, its builds join the line marked `automatic`, behind anything you
started (see [Automatic refresh](#automatic-refresh)). A queued build reads
its frames, grades and calibration again when its turn comes. When they
changed while it waited, it runs as a new build, and the card follows it. These controls need
write access. `POST /api/stack-activity/{job_id}/move` with
`{"position": n}` (0 is next) and `POST /api/stack-activity/{job_id}/cancel`
do the same from scripts; `GET /api/stack-activity` lists builds running first,
then the line in order, each waiting one with its `queue_position`; the
automatic refreshes under `scheduled`, each due one not yet planned marked
`waiting` with `waiting_for`;
and re-applies of processing waiting for their turn under
`waiting_reapplies`. A processing run is an entry
of `kind` `processing` whose `job_id` is its stretch id; its `processing`
object carries `operation`, `channel`, `stoppable`, the stack build and group
it processes as `stack_job_id` and `group_index`, and, while it waits,
`waiting_for`, or, once it runs, `stage`, `fraction` and
`started_unix_seconds`.
`POST /api/stack-activity/scheduled/run-now` starts one within seconds and
`/scheduled/skip` drops it until the next change; both take
`{"database_id": …, "project_id": …}`. Reopening **Stacks** re-attaches the stack panels to the
running job, so leaving the page and coming back restores the live per-card
progress instead of an idle panel.

## Open a target in PSF Studio

PSF Studio is a separate, experimental editor for color processing. It
starts from a target's channel stacks and keeps its own document of layers,
so nothing it does changes PSF Guard's previews. Studio saves its documents
to the project on this server, so another computer opens the same picture.

### Connect PSF Studio to this server

Install PSF Studio on the computer you browse from.

1. In PSF Studio, click **PSF Guard** in the top bar.
2. Under **Connect to a server**, enter this server's address, such as
   `guard.example.com` or `localhost:3000`, and click **Connect**.
3. On a server with sign-in, PSF Studio shows a code and opens the
   **Connect PSF Studio** page in your browser. Sign in if you need to,
   check that the page shows the same code, and click **Allow**.

PSF Studio keeps its connection in the macOS Keychain. The connection stays
while PSF Studio uses it: each day it is used, the server moves its expiry
to 90 days later, so it ends only after 90 days unused. The connection can
read projects, targets and stacks, and save Studio documents
and their exports to projects. It cannot grade frames, change plans, sync or
manage databases. With a read-only account, PSF Studio saves documents on
its own computer only.

**Settings › Server & access › Users › API tokens** lists each connection as
“PSF Studio on *computer*”. Click **Revoke** to sign that PSF Studio out; it
then shows the server as signed out and offers **Connect again**. **Sign
out** in PSF Studio's panel revokes the connection from the PSF Studio side.

### Open a target

In PSF Studio's **PSF Guard** panel, choose a database, a project and a
target. **Documents** lists the target's Studio documents, newest first,
with **New document**. Each document shows who saved it last, from which
computer, and how long ago. When another computer saved it in the last ten
minutes, the list says it may still be open there. Click **Open**. PSF
Studio fetches the document and the target's current channel stacks,
registers the stacks and opens the picture.

PSF Studio opens a target from its channel stacks. When the target has none
yet, the Documents column says so and shows **Build stacks in PSF Guard**,
and **Open** or a link explains the same instead of failing. The button
opens the target's Stacks page in your browser: click **Build stacks**
there, then open the target in PSF Studio again once the stacks are ready.

Click a document to list its earlier revisions beneath it, then choose one
and click **Open** to open that revision. PSF Studio opens it as a picture
of its own, so the newest revision on this computer keeps its edits. Your
edits to the earlier revision are saved as a new revision after the newest.

In PSF Guard, **Open *target* in PSF Studio** over a project's color stacks
does the same for the target's newest document. PSF Guard shows one link for
each target that has channel stacks. On a server with sign-in, the link
carries a ticket that works once, for about a minute. When PSF Studio is not
connected to this server yet, it asks whether to connect as your account
before it keeps the connection.

### Saving

PSF Studio saves the document to the project a few seconds after you stop
editing. The top bar shows “Saved to *server*”, “Saving to *server*…”, or
“Saved on this computer only” with the reason. When the server cannot be
reached, PSF Studio keeps saving on its computer and tries again later.
When you quit PSF Studio or close its window, it saves the document to the
server first, for up to 15 seconds.

The server keeps:

- every revision of the document, the last 50 and any revision an export
  came from;
- the files the picture's file layers show, such as one an external editor
  saved, since PSF Studio cannot make them again;
- exports. **Also save to the project** in PSF Studio's Export section is on
  for a picture from a server;
- a small preview image for lists. PSF Studio sends one with a save at most
  every ten minutes, always when you quit, and with each export. The
  preview of a save is drawn as the canvas draws the picture; an export's
  is made from the export itself.

The server does not keep what PSF Studio computes from the document: tile
stores, downloaded stacks and tool results such as star removal. Another
computer computes them again when it opens the document, which can take
minutes for some tools.

When the target's stacks were built again since the document was saved,
PSF Studio opens the document with the new stacks and says so. When the
stacks were registered to another frame or at another size, masks, heals
and the crop may fall in the wrong place: PSF Studio asks first, with **Open
with the new stacks** and **Cancel**.

When another computer saved the document first, PSF Studio keeps your edits
and shows **Save as a copy**, which saves them as a new document, and **Open
the newer version**, which discards them and opens the server's revision.

A picture open in PSF Studio can also be changed on its page in PSF Guard.
When PSF Studio's window comes to the front, and every minute while it is
there, PSF Studio asks the server for the picture's newest revision. When
that revision is newer than the one PSF Studio has, the top bar shows who
saved it, such as **Changed in PSF Guard by ana**, with **Open the newer
version**. PSF Studio does not replace the open picture: click **Open the
newer version** to go on from the server's revision. If you keep editing
instead, PSF Studio's next save is refused and it offers **Save as a
copy**.

**Save this picture to the target** in the panel puts a picture PSF Studio
opened from stack files on the chosen target, as a new document.

### Name a document

A document from a target starts with the target's name. A picture made
from stack files takes the OBJECT name in the first file's header. When the
header has none and the file is named by its hash, as PSF Guard's stored
stacks are, the picture is called “Untitled picture”. Such a picture takes
the target's name when you save it to a target or open it from one.

To rename a document in PSF Studio, click its name in the top bar, type the
new name and press Return; Esc cancels. The rename is an edit: **Undo**
reverses it, and the next save sends it to the server. On a project's stacks
page, an editor clicks **Rename** beside a document, types the new name and
clicks **Rename**. A rename there adds no revision, and PSF Studio takes the
new name the next time it saves or opens the document.

### A project's Studio documents

A project's stacks page lists its **PSF Studio documents** under **Stacks**,
in a framed section of their own above the color stacks. The documents are
listed by target, in the
project's target order, with each target's newest save first. A document
whose target is not in the project is listed last, under **Pictures with no
target in this project**. When the page shows one target, the list shows
that target's documents only. Each document shows its name and preview,
last revision, who saved it and when, and its exports, which you can
download. **Open in PSF Studio** opens that
document, and **Open in PSF Guard** opens its page in the browser: see
[A picture's page](#a-pictures-page).
An editor also has:

- **Save as a Color setup**, which saves the document's steps as a Color
  processing setup that color previews can start from. It works when every
  step is one PSF Guard's color pipeline runs; otherwise the page explains
  which step is not.
- **Delete**, which asks first and then deletes the document, its revisions,
  and the files no other document uses. A copy open in PSF Studio stays on
  that computer.

#### The picture the server renders

The preview beside a document is the server's own render of its newest
revision. You do not need to do anything: the server prepares and renders
the picture the first time the list shows it, and the header's job list
shows **Preparing *picture*** and then **Rendering *picture***. Preparing a
picture takes minutes for a large one; later renders of the same stacks
take seconds. The preview PSF Studio uploaded is shown until the render is
ready.

The server renders the picture with the code PSF Studio's export uses, from
the target's current channel stacks. When the stacks are built again, the
server renders the pictures it has rendered before again, in the
background.

The server runs a picture's processing tools on its own worker or on a
remote worker: RC-Astro's tools, GraXpert and Seiza's models. When the
server has no worker with a tool, it renders the picture without that tool
and without the tools that run after it, because each tool runs on the
result of the tools before it. The list shows **Not drawn on the server:**
with each part left out, such as “Noise reduction (not run)”. Point at the
line to read why each tool could not run; a tool that waits for an earlier
one shows which. To have the server run the tools, set the missing tool up
on the server or on a worker; **Settings › Workers** lists what each can
run. The next render includes them.

The uploaded preview stays when the server cannot render a picture:

- a picture made from stack files on another computer, which the server
  does not have;
- a picture whose channel stack is no longer on the server. Open the
  picture in PSF Studio to use the target's current stacks.

What the server prepares and renders is kept in the database's cache
folder, under `studio/`, and counts toward the cache's storage limit. PSF
Guard removes it when the document is deleted. Once an hour it also
removes what a picture no longer uses: what it prepared from stacks that
were built again since, an hour after it was last read, and a rendered
picture nobody opened in 30 days. The storage limit removes the least
recently used first, and never what a picture being prepared or rendered
is using. Nothing there needs a backup: the server makes it again.

### A picture's page

**Open in PSF Guard** beside a document opens the picture's page. The page
shows the picture as the server renders it and lets an editor change the
settings that need no canvas. A viewer sees the same page with its controls
disabled.

The page has three parts:

- **The tree**, on the left, lists the picture's rows in the order PSF
  Studio lists them, with PSF Studio's names. The final picture is on top,
  then the layers, the masks, the stars and lines, and the
  inputs. A row uses everything below it. An input's row shows the input
  after its steps. Click the arrow beside an input to list its steps, the
  last to run on top, and its **Stack** row at the bottom. Click the arrow
  again to fold them. Selecting a row does not fold or open an input.
- **The picture**, in the middle, is the server's render of the selected
  row: the final picture, the layers up to a layer, or an input after one
  of its steps.
- **The controls**, on the right, are the selected row's. Each control has
  the label and the range it has in PSF Studio.

The page's address holds the database, the project, the picture, its
revision and the selected row. Reload the page or share the link, and it
shows the same view.

#### Change a picture on its page

1. Click a row in the tree.
2. Change a control. The page shows **Unsaved changes**, and the server
   renders the picture with the change. The last picture stays on screen
   meanwhile, with what the server is doing, such as “Queued” or
   “Rendering, 40%”. A change to a layer or to a step of the whole picture takes
   seconds. A change to a step of an input, such as a Stretch step's
   settings, has the server prepare the picture again, which takes longer.
3. Click **Save**. PSF Guard saves the picture as its next revision, and
   the earlier revisions are kept. The controls are disabled until the save
   is answered. **Discard changes** asks first, then returns the picture to
   the saved revision.

Nothing is saved until you click **Save**. PSF Guard asks before you leave
the page with unsaved changes.

To change the picture's recipe, click **Recipe** at the top of the page.
Click a recipe to select it: the dialog shows what the recipe replaces.
Then click **Use this recipe**, or **Cancel** to keep the picture as it
is. A recipe replaces the layers that show your inputs, and every group,
with its layers. Adjustment layers stay. The recipe the picture uses
shows **In use**.

To add one thing and keep the rest of the picture, click a choice under
**Add to this picture** in the same dialog, such as **Hydrogen as
luminance** or **Masked stretch with a Curves layer**. The dialog lists
each change the choice would make to this picture; a change in bold
removes or replaces something the picture has. Then click **Make these
changes**. A choice the picture already has shows **In the picture**. A
choice that puts stars on layers of their own is listed only when a star
removal tool has already taken those stars out: PSF Studio runs that
tool, and this page cannot. See
[Add one thing to a picture without starting again](../studio/README.md#add-one-thing-to-a-picture-without-starting-again).

What you can change on the page:

| Row | Controls |
|---|---|
| **Final picture** | **HDR**, **Headroom** and **Knee**. **Add step** adds a step on top of every layer: Exposure, Black point, Curves, Tone curve, Tone and color, Output stretch, White balance, Saturation, Color mixer, Color grading, Green reduction, Color noise reduction, Compress highlights, Multiscale HDR, HDR to SDR, Unsharp mask, Local histogram equalization, Glow or Pixel math. |
| A layer or a group | Shown or hidden, **Opacity** and **Blend**. |
| A step | On or off, the step's settings, and **Opacity** for a step of a layer or of the picture. **Remove step** removes a step that **Add step** can add. |
| A layer or a step with a mask by brightness | **From**, **To** and **Softness**. |

A step's settings are the ones PSF Studio's inspector has: a stretch's kind
and its sliders, Tone and color, a tone curve's regions, Color mixer, Color
grading, the multiscale steps, deconvolution, background extraction's
amount, method and model, the narrowband balance, and a Pixel math step's
expressions. A number outside a control's range is held to the range.

PSF Studio edits everything that needs its canvas or a file on your
computer. The page lists these under **Edited in PSF Studio** for the
selected row, with **Open in PSF Studio**:

- the crop and the rotation;
- healing;
- painting a mask, and making a mask or an input;
- adding an input, and a layer that shows a file;
- a background extraction's reference image and protected regions;
- a tone curve's points, which the page shows as they are;
- a processing tool's settings, which come from the tool on the computer
  that runs it;
- the eyedropper.

A recipe that shows the stars a star removal tool takes out is chosen in
PSF Studio, which adds the tool to each input and runs it.

#### Write pixel math on a picture's page

A Pixel math step computes each pixel of the picture from an expression you
write. To add one, select **Final picture**, choose **Pixel math** under
**Step to add** and click **Add step**. The new step changes nothing until
you write an expression.

1. Under **Expressions**, choose **One for RGB** to write one expression
   that PSF Guard applies to red, green and blue in turn, or **Split** to
   write an expression for each channel. PSF Guard keeps what you wrote in
   both.
2. Type the expression. PSF Guard applies it when you leave the field, or
   when you press Ctrl+Enter (Command+Enter on a Mac). Enter alone starts a
   new line.
3. Under **Result**, choose **As computed** to keep each value the
   expression gives, or **Rescale** to scale a result that leaves the
   picture's range back into it, in proportion.

In an expression:

- `r`, `g` and `b` are the red, green and blue of the picture beneath the
  step, and `l` is its luminance.
- `t` is the current channel, in one expression for all three.
- An input's name, such as `Ha` or `OIII`, is that input after its own
  Stretch step. A step reads up to eight inputs.
- `~x` is `1 - x`, and `^` raises a value to a power.
- The functions are `min`, `max`, `mean`, `iif(condition, then,
  otherwise)`, `rescale(x, low, high)` and `mtf(midtones, x)`.
- To reuse part of an expression, name it on a line of its own, such as
  `m = OIII ^ ~OIII`, and use the name on a later line.

While the text in a field differs from the step's expression, the field's
label shows **Not applied yet**. When an expression cannot be read, or
names an input the picture lacks, the label shows **Not applied**, and the
page shows what is wrong and lists the picture's inputs. The expression
stays in the field so you can correct it, and the picture stays as it was.

To start from a ready-made expression, choose one under **Template** and
click **Use template**. The template replaces the expressions shown. The
list has the templates the picture's inputs can fill: a template that
needs SII is left out of a picture without it.

**Opacity** sets how much of the step's result the picture takes. To limit
the step with a mask, add the mask in PSF Studio.

#### When someone else saved first

When a newer revision was saved while the page was open, in PSF Studio or
on another page, **Save** is refused. The page shows who saved the newer
revision and when, and keeps your changes on screen. **Open revision *N***
discards your changes and opens that revision; **Keep editing** leaves the
page as it is, so you can note your settings first.

The page also checks for a newer revision while it is open. When it finds
one, a message over the picture shows who saved it and when, with **Open
revision *N***. **Save** is disabled from then on, because the server
refuses a save that starts from an older revision.

#### What the server leaves out

A row whose processing tool the server cannot run shows **Not drawn on the
server** with the reason, and a tool that has not run yet shows **Tool not
run**. Under the picture, **Not drawn on the server:** lists what the
rendered picture is without. See
[The picture the server renders](#the-picture-the-server-renders).

#### Export a picture from its page

1. Under **Export**, choose a **Format**: **TIFF, 16-bit**, **TIFF, 32-bit
   float**, **PNG, 16-bit**, **JPEG, 8-bit**, **FITS, 32-bit float**,
   **XISF, 32-bit float** or **AVIF, HDR**. A JPEG of an HDR picture
   carries a gain map, which an HDR display shows the picture's brightest
   areas with.
2. Leave **Keep in this picture's exports** on to list the file with the
   picture's revision on the project's stacks page.
3. Click **Export**, then **Download the export** when the file is ready.

The export is of the final picture. With unsaved changes on the page, the
export is of the picture as the page shows it and is not kept in the
picture's exports: save first to keep an export with its revision.

If the server refuses to say where an export stands, for example because
your session ended, the page shows the reason and **Export** is available
again.

### Where the server keeps PSF Studio files

Each database has one folder on the server for the files PSF Studio saves
to it. The folder holds what PSF Studio cannot make again:

- each picture and its history (the last 50 revisions, and every revision
  an export was made from);
- files saved from an external editor;
- image files that a picture's layers show;
- exports, and the small preview of each picture.

Tile stores and tool results are not kept there. PSF Studio makes them
again when it opens a picture, and the server keeps its own in the cache
folder; see [The picture the server renders](#the-picture-the-server-renders).

To see the folder, open **Settings**, choose the database, open **Database
& files** and click **Edit database**. **PSF Studio files** shows the
folder in use, and how many pictures and exports it holds and their size.
The default folder is `studio-documents/<database>/` beside PSF Guard's
settings file. An existing setup keeps using it; you do not need to do
anything.

To move the files to another folder, on a server that allows database
management:

1. Enter the new folder in **Move PSF Studio files to** and click **Preview
   move**. The preview shows how many files and how much data the move would
   copy. Nothing is moved yet.
2. Click **Move files**. The header's job list shows the move's progress.
3. Wait for the move to finish. The database then uses the new folder, and
   PSF Guard removes the files from the old one.

While the files move, PSF Studio can open this database's pictures but
cannot save to it: the server refuses the save and explains why. Save again
when the move finishes.

A move carries only PSF Studio's files: each picture's folder, and the
files PSF Studio stored in the `files` folder. Any other file or folder in
the old folder stays there, untouched, and the old folder itself is removed
only when nothing is left in it. The preview counts only the files that
would move.

PSF Guard refuses a new folder that is inside the folder in use or holds
it, that another database uses for its PSF Studio files, that is an image
folder of any database or is inside one or holds one, or that is one of the
server's cache, stack or calibration folders. The message shows which
folder overlaps. Choose a folder of its own for the PSF Studio files.

PSF Guard copies each file to the new folder before it removes the file
from the old one, and never overwrites a file that is already in the new
folder. When the new folder holds a file of the same name with different
contents, the preview shows which file, and the move does not start. Choose
an empty folder.

If a move stops part way, because you clicked **Stop move** or the server
stopped, the files are still in the old folder and the database still uses
them. **PSF Studio files** then offers **Finish move**, which copies the
rest, and **Undo move**, which removes the copied files from the new
folder.

To go back to the default folder, leave the field blank, then preview and
move as before.

If the folder you chose is on an external or network drive and the drive is
not connected, PSF Guard does not create the folder again or show the
database as empty. **PSF Studio files** shows that the folder was not
found, the project page cannot list the pictures, and PSF Studio cannot
open or save them: the server answers each request with the folder's path.
Connect the drive and try again. PSF Guard creates only the default folder
when it is missing.

A full backup holds each picture, its revisions and its history, and leaves
out the image files: exports, previews, files saved from an editor and
files that layers show. Copy the folder's `files` folder to keep those. See
[PSF Studio pictures](BACKUPS.md#psf-studio-pictures).

### From the command line

`psf-guard studio` prepares a target's picture without PSF Studio's panel.
On a server with sign-in, set `PSF_GUARD_TOKEN` to an API token from
**Settings › Server & access › Users › API tokens** rather than passing
`--token`, which every user of the computer can read:

```bash
PSF_GUARD_TOKEN=psfg_… psf-guard studio --server https://guard.example --db DATABASE --project PROJECT --target TARGET --folder ~/Pictures/studio
```

## Channels from a color camera's stack

A one-shot-color camera's channel builds one stack with three planes. Its
card shows the calibrated color preview. PSF Guard also splits the stack
into channel stacks, so color builds and PSF Studio can use them as they use
a mono filter's stacks.

Choose what the stack is split into with **Split into** on its card:

- **RGB**: red, green and blue channel stacks. Use it with no filter or a
  broadband filter. **Combine channel stacks** then offers RGB for the
  target.
- **Dual narrowband (H-alpha and OIII)**: H-alpha and OIII channel stacks,
  for a dual-band filter such as the L-eXtreme. **Combine channel stacks**
  then offers the HOO and Foraxx-HOO palettes.
- **Dual narrowband (SII and OIII)**: SII and OIII channel stacks, for a
  dual-band filter that passes no H-alpha.

PSF Guard suggests a mode from the filter's name and marks it in the list:
dual narrowband for names such as `L-eXtreme`, `L-eNhance`, `L-Ultimate`,
`ALP-T`, `NBZ`, `Dual` or `Duo`, and RGB for any other name. The mode
applies to every stack of that filter in the project. Changing it needs an
editor.

When you choose a mode, PSF Guard saves it and starts a job that splits the
project's stacks of that filter. The card shows the saved mode and
**Splitting the stack…** while the job runs, then lists the channel stacks.
The job has a row in the header's job list, **Splitting color stacks into
channels**, with Stop. A stopped split keeps the saved mode and the channel
stacks already written.

If a split fails, the card keeps the saved mode and shows the reason. Fix
the cause, such as a stack file on a volume that is away, then click
**Split the stack** on the card. The button is shown whenever the stack has
no channel stacks and no split is waiting or running.

PSF Guard refuses a mode for a filter the project has no color stack for.
When two projects are merged, the modes chosen for the merged project's
filters move with its stacks; a filter both projects chose a mode for keeps
the mode of the project that remains.

A target with a broadband set and a dual-band set has red, green, blue,
H-alpha and OIII channel stacks. Color builds treat them as a mono setup's:
narrowband with RGB stars, and continuum subtraction, become available.
Each channel is labeled with the filter it came from, such as
`Ha (from L-eXtreme)`.

The split runs as the last step of each build of the stack, and as a job
when you choose a mode. It reads the stack's FITS as integrated, before
color calibration. The
channel stacks are derived files: PSF Guard makes them again from the
stack when the stack is rebuilt, the mode changes, or Seiza's split
changes.

The dual narrowband modes separate the two lines by how a Sony IMX571
color sensor (ASI2600MC, QHY268C) records each: H-alpha mostly in red,
OIII in green and blue. For another sensor, send its responses to the
`osc/modes` route; see
[one-shot-color processing](design/osc-processing.md#changing-the-responses),
which also gives what was measured.

## Comets

A comet moves against the stars, so a stack made on the stars smears it
along its path. Each channel of a comet target builds two stacks of the same
frames:

- the usual stack made on the stars, in which the comet smears;
- a stack made on the comet, labeled **on the comet**, in which the comet
  holds still and the stars trail.

A color picture can join the two, with sharp stars and a sharp comet.

### Make a target a comet

A target whose name is a comet's name in Seiza's minor-body catalog, or its
designation, is a comet: "C/2025 A6 (Lemmon)" and "C/2025 A6" both stack on
C/2025 A6 (Lemmon). This holds for targets made in N.I.N.A. as well as in
PSF Guard. The Stacks page shows the comet above the color pictures for the
target in scope, or for the project's only target.

To choose the comet yourself, click **Choose a comet**, search by name or
designation, and pick it from the list. The list shows the brightest comets
first, with the magnitude the catalog predicts for now. **Not a comet**
stops a target named for a comet from stacking on it, and **Use the target
name** removes your choice. The next build of each channel uses the change;
stacks already built keep theirs.

The catalog comes from **Settings → Seiza catalogs**. A comet the catalog no
longer has stacks on the stars only.

### How a stack follows the comet

PSF Guard works out the comet's track across the reference frame from the
comet's orbit and the reference frame's plate solution. The positions are as
seen from the site in the frames' `SITELAT` and `SITELONG` headers, so the
track follows the comet's parallax through the night. Seiza registers each
frame on its stars, then moves it by the comet's motion between the
reference frame's time and the frame's own (`DATE-AVG`, or `DATE-OBS` and
half the exposure).

The stack made on the comet therefore needs:

- a plate solution of the reference frame, from a pixel solve or the
  frame's own WCS;
- a capture time in every frame's headers.

Comet stacks build on this server, not on remote workers.

Each comet stack's card shows the comet's rate in pixels an hour, and how
far the nucleus of each frame fell from the reference frame's once the frame
was moved. A median of a pixel or less means the track followed the
nucleus. A larger value points at an old orbit in the catalog or a wrong
site.

The stack's FITS records the nucleus (`CMTNUCX`, `CMTNUCY`) and the ends of
the comet's path across the stack made on the stars (`CMTPTHX1` to
`CMTPTHY2`), as Seiza's own comet stacks do. PSF Guard adds the comet's
motion (`CMTRATEX`, `CMTRATEY`, in pixels an hour) and the moment the stack
holds it (`CMTJD`).

### Build a color picture of a comet

On a comet target's RGB and LRGB cards, **Comet** chooses the picture:

- **Over the stars** joins each channel's two stacks. A new card starts
  with it.
- **Trailed, as stacked on the stars** composes the star stacks alone, as
  for any target.

To join a channel, PSF Guard removes the stars from both of its stacks with
StarXTerminator. It moves the starless comet to where the comet was at the
reference channel's time, then puts the star stack's stars over it with
Seiza's `compose_comet`. Near the nucleus the comet stack's own pixels stay,
since a star removal can take parts of the coma for stars. Along the
comet's path the star layer is left out, since it holds pieces of the
smeared comet there. The joined channels then register, calibrate and
stretch like any others.

A comet picture needs:

- StarXTerminator on this server or a connected worker;
- each channel's stack made on the comet, built by this release or later.
  An older comet stack does not record the comet's motion; build the
  channel again.

A comet picture runs no deconvolution or RC-Astro tools on each channel,
because it removes each channel's stars itself. Use RC-Astro on the color
channels together instead.

To process the comet further, open the target in PSF Studio. It opens both
stacks of each channel and starts with the **Comet over its stars**
recipe; see [Process a comet](../studio/README.md#process-a-comet).

## Stacks made by WBPP

**Stack in WBPP**, beside **Build stacks**, runs PixInsight's WBPP on the
server for the project, or for the target chosen in the header; it opens the
same run dialog as the Library's project cards, needs an editor, and
shows the run's state while one is queued,
running or finished. With a target chosen it shows only that target's run.
For a project with several targets it asks for a target first: WBPP stacks
a project's targets together, so PSF Guard cannot import their masters as
separate target stacks.
A WBPP run started from PSF Guard ends by taking its master lights in as
stacks before PixInsight takes the next run, and the page shows them as soon
as they are in. **WBPP stacks**, below PSF Guard's own in **Stacks**, shows each one
with a preview and its FITS, and the **Combine channel stacks** section offers
it as a channel source marked *WBPP*: choose, for example, L, R, G and B from
WBPP and PSF Guard composes the color preview, with the same background,
stretch and processing as for its own stacks. When that fails the section
says why, and **Take in the last run** appears to try again. It reads only that run's folder, and it needs an
editor, like starting a run.

- One master per filter and exposure is taken: without drizzle first, since
  drizzle changes the scale and color composition aligns channels of one
  scale, then cropped. A drizzled master is taken when it is the only one.
- WBPP groups frames by filter, exposure and binning, not by target. Masters
  are tied to a target only when a project's run covered one: a run for one
  target of the project, or for a project with one target. A run across
  several targets mixes them, and its masters are not taken in.
- WBPP records no frame count in a master. When the run left a log, PSF
  Guard reads from it how many lights each master integrated, and **WBPP
  stacks** shows that count. Other cards say *WBPP master*.
- PSF Guard keeps a copy of the run's log with each stack. **WBPP log** on
  the stack's card downloads it, and it stays available after the WBPP
  output folder is deleted.
- WBPP stacks live in their own index, `wbpp-project-<id>.json`, so they never
  replace PSF Guard's stack of the same channel. A newer master for the same
  target, filter and exposure replaces the older one there.
- A color preview built from WBPP channels is kept apart from one built from
  PSF Guard's stacks of the same filters, and a rebuilt PSF Guard stack never
  takes a WBPP channel's place in a remembered preview.
- PSF Studio opens a target from PSF Guard's stacks when a channel has a
  stack from each. Choose **Stacks WBPP made** in PSF Studio's **PSF Guard**
  panel to open it from WBPP's masters.
- **Combine channel stacks** shows a card marked *WBPP* that composes the
  masters when they cover the channels a preview needs (Hα and OIII at least
  for narrowband). It appears in a project that splits stacks by exposure,
  and beside PSF Guard's own stacks in one that does not. A target with only
  WBPP masters and no exposure split has one card, which uses them.
- The target's other cards use PSF Guard's stacks when each channel has
  exactly one. Otherwise they ask you to choose each channel, so PSF Guard
  stacks and WBPP masters are never mixed unless you choose them.
- A master's label gives its sub-exposure, such as `R (WBPP, 300 s)`. When
  WBPP made two masters of one filter at different exposures, the WBPP card
  says so and stays disabled. Choose the master in **Custom combination**,
  or in the card's source lists when the project does not split exposures.
- A master that cannot be read is listed as skipped and the rest go in.

### Add masters from a WBPP run you ran yourself

A folder import also adds WBPP master lights it finds, for a WBPP run that
PSF Guard did not start. Click **Import** on the database and choose
the WBPP output folder, or a folder that contains it. The preview lists each
master with the target it belongs to. Confirming the import adds the lights
and calibration frames as usual, then adds each master as a WBPP stack of
its target. See
[WBPP master lights](IMPORTING.md#wbpp-master-lights).

## Stop a build

**Stop** appears beside the build buttons while a build is queued or running.
The stop takes effect between frames, between channels, and between the
frames a calibration master reads, so it lands within one frame's work rather
than instantly. A master stopped part way writes nothing.
No partial stack artifact is published: a channel that stops before its FITS and preview
are written leaves no artifact, and the card says the channel was stopped.
Its temporary live image disappears from the card.
Channels that already finished keep their previews and are remembered as usual.
Build again when you are ready; a stopped job is never reused as a cached
result.

## How deep is deep enough

Every stack build measures how its signal-to-noise ratio grows with depth, and
the card draws the result. When every accepted frame has the same known
exposure, the card also compares that curve with ideal averaging and estimates
what more frames would buy. Mixed or missing exposure lengths keep the measured
curve, but PSF Guard withholds that model-dependent verdict instead of treating
unequal frames as interchangeable.

For equal exposures, perfect averaging halves the noise for every four frames,
so noise should fall as the square root of the frame count. On the card's
log-log chart that ideal is a straight dashed line, and the solid line is what
your frames actually did. The gap between them is the reading.

![A 90-frame Ha stack whose curve sits above the square-root ideal](stack-snr-curve.png)

The stack above ran in quality order, which is why its curve rises above the
ideal after their shared first point: the best frames went in first, so the
early depths beat what averaging alone would give, and the line settles back
towards the ideal as the weaker frames arrive.

### What is measured, and what is predicted

Mosaics report SNR for the covered canvas at each checkpoint, together with
the covered fraction and mean frames per covered pixel. Adding a panel changes
the sky area and can add much shallower pixels, so the measured SNR can dip or
flatten even when no frames have harmed the stack. PSF Guard keeps each
checkpoint's own measured signal and withholds the same-field square-root
comparison, verdict and extra-frame forecasts for mosaics.

Saved mosaic curves also use this interpretation. Coverage is shown for new
builds; older curves show **Not recorded** rather than estimating missing
coverage. Existing stacks do not need rebuilding to correct their plots.

![Mosaic SNR report with canvas coverage and mean pixel depth](images/mosaic-snr-coverage.png)

The curve is measurement. The stack accumulator already holds the integration
of every frame pushed so far, so the build reads it on the way past instead of
integrating the same frames again once per depth: depths double — 1, 2, 4, 8,
16 and so on, plus the full set — which keeps the whole curve to about nine
extra batch boundaries across five hundred frames and costs no extra pass over
the pixels.

At each depth the build records:

- **Noise**, a robust two-dimensional difference measurement scaled to a
  standard deviation. It removes a local linear sky gradient, reads both axes
  so row or column banding cannot disappear, and uses medians so stars do not
  set the result. What remains is the pixel-scale noise of the integration —
  the quantity that should fall as the square root of the frame count for
  comparable exposures.
- **Background**, the median sample.
- **Signal**, how far the brightest one percent of the frame sits above that
  background.

For a single field, every depth's ratio is read against the deepest depth's
signal, not its own. A target's flux does not change as a stack deepens; only
the noise does. But the
brightest-percent statistic is itself lifted by noise where the stack is
shallow — a one-frame stack's brightest percent is part star and part noise
peak — so reading each depth against its own signal would write that bias into
the ratio and flatter the early frames. Each depth keeps the signal it
measured, which is worth seeing when it drifts: that is normalization moving,
not the sky.

Everything past the curve is prediction, and is labeled as such. For equal,
known exposures, the fitted exponent, how far short of the ideal the run falls,
where the returns flattened, and how many more frames a further five or ten
percent would take all come from a least-squares fit through the deeper part of
the curve. If those deeper measurements do not establish a consistent trend,
PSF Guard labels the result inconclusive and withholds the projection.
It also applies a scatter threshold before calling a run worse; a tiny upward
wobble is a plateau, not evidence that later frames hurt.

The verdict is one word:

| Verdict | What it means |
|---|---|
| Inconclusive | The deeper measurements do not fit one stable direction, so PSF Guard makes no projection. |
| Still improving | Noise is falling at three quarters of the ideal rate or better. More frames pay. |
| Diminishing returns | Noise is still falling, but each frame buys well under what it should. |
| Plateau | Noise has all but stopped falling. More frames like these will not help. |
| Getting worse | Noise rose over the deeper part of the run. |

A plateau is usually a floor the frames cannot get under: light-pollution
gradient residual, a fixed pattern an undithered run cannot average away, or
walking noise. It is a reason to change something about the acquisition, not to
shoot more of the same.

### Capture order or quality order

The **Order** control decides which question the curve answers.

**Capture sequence** is the default. The server seeds the stack with its
best-graded registration reference, then integrates every other eligible frame
chronologically. The curve therefore shows how the captured sequence grows
after that fixed reference; it is a broad time trend, not a claim that the
reference itself was the first exposure. It costs nothing because this is the
order the stacker already integrates in.

**Quality** puts the best-graded frames first. Its curve reads as the frames
you would keep before the ones you would throw away, so the depth where it
leaves the ideal is where the weaker frames stop paying for themselves — the
answer to "which of these should I reject?". A span where the noise rose is
called out under the chart.

Quality order integrates every frame again. A frame added later can sort into
the middle of the order, and the accumulator has already integrated everything
that would come after it, so a quality build never resumes from a checkpoint
and never writes one. Your capture-order checkpoint is left untouched, and a
quality build is a full restack every time. It is a question you ask
deliberately, not a default.

The best-graded frame is the registration reference under either server order.
Only what follows it changes. A resumed capture sequence is used only when its
saved ledger is an exact prefix of the new sequence; a backfilled exposure or a
changed reference forces a full restack.

### Folding the chart away

Click **Signal-to-noise vs depth** on any card to fold the chart away, the same
way frame decisions and view processing fold. The choice is remembered across
reloads and applies to every card, so folding it once is enough.

Folded is not hidden. The heading keeps the frame order and the verdict beside
it, so a glance still answers whether more frames are worth shooting — you lose
the chart, not the answer. And nothing about the build changes: it measures the
curve either way and still writes it to the FITS header, the JSON sidecar, and
the resume checkpoint.

The chart is folded only by this control. It never collapses on its own because
a channel is small or a reading looks dull.

### Where the curve goes

The card draws it live as the build passes each depth, and keeps it with the
finished result. It is also published three ways:

- as JSON beside the stack's FITS, at
  `/api/db/{db}/stack-previews/{job}/{group}/snr`; the card receives the same
  data in job status, and the endpoint serves an atomic sidecar that survives
  a server restart;
- as `SNRORDER`, `SNRNOISE`, `SNRVALUE`, `SNRSLOPE`, and `SNRVERDT` cards in
  the downloaded stack FITS;
- inside the resume checkpoint, so a target stacked one night at a time still
  ends with one curve over the whole season rather than one per session.

### Without a catalog

`psf-guard stack-snr` runs the same measurement over a folder:

```bash
psf-guard stack-snr /path/to/lights
psf-guard stack-snr /path/to/lights --order quality --csv curve.csv --json curve.json
psf-guard stack-snr /path/to/lights --weight-by-noise
```

`--weight-by-noise` applies the same inverse-noise weights as the stacking
method's **By noise**, relative to the first frame, and prints each frame's
weight and noise. The command otherwise keeps the classic method.

It stacks the frames raw — calibration lives in the catalog, and a folder has
none to match against — and prints the curve and its reading. Its quality order
ranks frames by detected stars against their sharpness rather than by a catalog
grade, so it need not agree with the server's order frame for frame. Unlike the
server, a capture-order folder run has no separately chosen registration
reference, so its first frame and every point after it are chronological.

## Coverage and rejection maps

Each stack PSF Guard builds keeps two maps of itself:

- **Coverage** shows how many frames reached each part of the stack.
  Dithering leaves the edges with fewer frames than the middle, and a
  mosaic has more frames where its panels overlap. A part that fewer
  frames reached is noisier.
- **Rejected samples** shows how many samples the stack left out at each
  part. The stack leaves out a sample that differs from what the other
  frames recorded at the same place, such as a satellite trail or a cosmic
  ray hit.

To see the maps, open **Coverage and rejection maps** on the stack's card.
PSF Guard reads the maps when you open the section. White is the highest
value on the coverage map. On the rejection map, white is the value that
99 of 100 cells stay at or below, so a few cells with many rejected samples
do not leave the rest of the map black. The text under each map gives its
range.

Each map is a grid of at most 128 by 128 cells over the stack, and a cell
holds the mean over its pixels. The maps show which part of a stack is
thin or lost many samples; they do not show single pixels. Seiza measures
both maps in its stack report, and PSF Guard turns them the way it turns
the stack, so the maps match the preview.

A stack built before PSF Guard kept the maps has none. The section then
shows **PSF Guard has no maps for this stack.** Rebuild the stack to get
them.

PSF Guard stores the maps as `group-N-maps.json` beside the stack's FITS,
and serves them at `/api/db/{db}/stack-previews/{job}/{group}/maps`. A
worker that builds a stack sends the maps back with the stack. PSF Studio
keeps the same file beside each stack it builds, downloads the maps with a
server picture's stacks, and shows them on an input's **Stack** row: see
[See a stack's coverage and rejection maps](../studio/README.md#see-a-stacks-coverage-and-rejection-maps).

## Stack orientation

A stack keeps the rotation of its reference frame. Registration matches star
triangles at any angle, so frames taken on either side of a meridian flip land
on the same grid without a reprojection, and the result looks like the frames
you graded. The downloaded FITS carries the reference frame's own WCS when it
has one.

### Which side of a meridian flip

A German equatorial mount turns the field 180 degrees when it flips. Both
halves of such a night stack cleanly, but the reference frame alone decides
which way up the result comes out, and the reference is whichever frame scored
best — it can sit on either side of the flip, and it can move to the other
side when a regrade or a quality rescan changes the scores.

So PSF Guard turns the finished stack when the reference faces the wrong way,
choosing that by the strongest anchor it has. The turn is an exact reversal of
the pixel order, so it costs no resampling and loses no accuracy, and it is
always a half turn — the camera's own rotation is kept either way.

1. **The sky.** A cached pixel-derived solve of the reference frame, or a valid
   embedded FITS WCS, says which way north points across the frame. PSF Guard
   publishes with north the upper half of the frame. No plate solve is run for
   this; if neither is already there, it falls through. A matrix that cannot
   describe a sky rotation is not trusted over the anchors below it.
2. **The pier.** Failing that, the reference frame's `PIERSIDE` header. A pier
   side on its own says nothing about where north is, so PSF Guard reads every
   reference frame in the build before it stacks anything, and learns from any
   channel that reported both which way a west-of-pier frame faces. Channels
   that were never solved then follow that mapping instead of an assumption
   that need not match. Frames that disagree are counted rather than trusted in
   order, so one bad solve cannot invert the rest. When nothing in the build
   was solved there is nothing to learn, and the shared assumption still leaves
   every channel agreeing with the others.
3. **Its own exposure.** Failing both, whichever way most of that stack's own
   integrated seconds faced.

The first two anchors are absolute, so every channel of a target reaches the
same answer and the cards agree. The third only knows about one stack: it keeps
that stack facing the way most of its night was shot, but two channels whose
reference frames sit on opposite sides of a flip can still come out half a turn
apart. Solve one frame per channel, or record `PIERSIDE`, to pin them together.

A night that never flipped is never turned, and the choice does not move when
quality scores change the reference frame. Each card records which anchor
decided it, as `sky_anchor`, `pier_side`, or `exposure_majority`.

PSF Guard records the source-to-output mapping on every stack, so
source-artifact search maps a selected stack region back to the right source
pixels, and background protection maps catalog bounds forward onto the stack.
That mapping is the identity for an untouched build and the half turn for a
turned one, so both consumers follow the published pixels without special
cases.

### The shared north-up grid

A caller can ask for the canonical celestial frame instead — north up, east
left — by sending `north_up: true` when it starts a build. Several stacks then
share the north-up convention. Mosaic builds keep Seiza’s expanded canvas. The UI never sets it; each
card and inspector shows the `N ↑ · E ←` marker only for a stack built this
way.

An oriented build reprojects the integration after registration and expands the
output grid to keep the source frame's four corners, so a rotated camera
produces blank, masked wedges around the valid sky footprint instead of losing
data to a crop. PSF Guard first uses a current pixel-derived solve, then a valid
embedded FITS WCS. If neither exists, it plate-solves the reference frame before
it publishes the result. The build fails with a catalog or solve error when it
cannot prove the orientation; it never marks an unknown view as sky-up. The
FITS then contains a replacement TAN WCS for the reprojected pixels and records
`SKYORIEN='N-UP E-LEFT'`. A color preview registers its channel stacks onto the
reference channel's grid, so RGB, LRGB, and narrowband outputs inherit whichever
frame their channels were built in.

## Automatic refresh

Once a project's previews have been built, PSF Guard can keep them current on
its own. Turn on **Automatically refresh stack previews** under Settings →
Stacking → Stack previews. It applies to every database on the server and is
off by default.

A refresh rebuilds what the project's cards remember: the same targets and
channels, the same Accepted-only policy, order, and per-channel calibration
choices, over the frames the project holds now. It uses the server's current
stacking method and scoring defaults (see
[scoring defaults](SCREENING.md#scoring-defaults)), so a change to either
reaches the next refresh. A card built with other scoring, which shows
**Out of date — scoring settings changed**, is stacked again with the
defaults by that refresh, and the job list shows it as one to restack.
Its color previews are composed again afterwards, as after any
build (see [Color previews from channel stacks](#color-previews-from-channel-stacks)). Like **Build stacks**, it
queues one build per channel, the same builds a person's Build stacks makes,
so after either one only the channels whose frames or grades changed stack
again; the rest are cache hits.

**Also stack channels that have no stack yet** goes further: a channel with
two or more usable frames, one of them captured recently enough, is stacked
on the next refresh too, with the settings of the
project's other cards (for a project with none: every frame that is not
rejected, and capture order), scored with the server's defaults,
so frames that arrive are stacked before anyone opens the project. **A new
channel needs a frame from the last (days)** sets how recent (a week by
default); older channels are left alone, so turning it on does not stack a
whole catalog. **Also stack old channels, of any age** drops the cutoff: each
database's next refresh (every database's, after a restart) then stacks every
channel there without a stack,
which on a large catalog keeps the stacker busy for a long while, as
background work that yields to anything you start.

A refresh also composes a target's first color preview once its channels are
stacked, with the pipeline of the default Color setup (see
[Default color setup](#default-color-setup)). This includes a target whose
channels were already stacked and only came back from the cache. PSF Guard
reads the default setup at each refresh, so a setup you mark as the default
applies from the next refresh on. A target that already has a color preview
keeps it: the preview follows its channels, as after any build. If a target's
first color preview fails, later refreshes do not try the same composition
again while the server keeps the failed job, at most until it restarts. To try
it again, click **Build** on its color card.

A refresh waiting for its delay does not appear in the header's jobs list
or count. Once it is due, the scheduler checks within 15 seconds. It plans
the refresh when nothing you started has run for the last 30
seconds, no automatic build is already queued or running, and no quality
analysis of its database runs. Planning reads every light's header in the
background. The refresh then queues one build per channel, marked
`automatic`. Automatic builds run after every build
you queued, one at a time, and starts none while work you started runs
anywhere on the server, such as a quality scan. The header lists them as
queued under **Automatic**. Until a due refresh is planned, the header
lists it as **Refreshing stacks**, marked **waiting**, with what it waits
for, and counts it with an hourglass beside the running count.

A build you start pauses a running automatic build at its checkpoint. The
automatic build returns to the queue ahead of other automatic builds.
It resumes from its checkpoint after your work. If frames or grades changed,
PSF Guard rebuilds the affected results. An automatic build
you stop yourself stays stopped. A refresh is never listed twice: once its
builds are in the line, its row becomes those builds. A refresh that would find only cache hits does
not start a build, nor does one whose channels an earlier refresh of the same
database already covers. When a refresh finds an older finished build of the
same frames, the card points back at it instead of stacking again.

What queues a refresh, and how long it waits first:

- **New frames** — an import, a remote upload, or a scan of quality metrics
  finishing — wait for the arrival delay (5 minutes by default). Each further
  arrival pushes the refresh out again, so a night's stream of uploads is
  stacked in batches; a stream cannot push it past four delays from the
  first arrival.
- **A sync** — a scheduler sync or a database transfer — waits the same
  arrival delay.
- **Grade changes**, by hand or by a regrade, wait for the grade delay (15
  minutes by default) because grading is interactive. Each further change
  pushes the refresh out again, up to four delays. New frames outrank waiting
  grades and pull the refresh in to the arrival delay.
- **New scoring defaults**, saved in Settings → Review → Grading & display or with the Scoring
  control's **Save as default**, refresh every database's projects after the
  arrival delay, when the values differ from the old ones. The first
  editor's copy at the update counts as a save. When that editor's values
  are the built-in ones, nothing changes, so cards stacked with other
  scoring wait for the next refresh, whatever queues it.

A refresh runs on the same single stacking worker as any other build, as
background work that yields to previews and quality scans, waits while a
quality scan of that database runs, and steps aside for you: starting a
build, a color composition, a stretch, or an artifact search stops the
automatic build or color recomposition running on the worker, which goes
back in the line and resumes after your work. A recomposition's finished
RC-Astro steps stay cached. Starting the very build the refresh queued or
is running simply makes it yours, and moves it ahead of the automatic
builds. The header's background
jobs queue marks automatic builds `automatic`. A refresh follows only the
cards the grid shows and, with new channels on, projects with recent frames,
and never changes the calibration library, grades, or files. Target merges, exposure
moves, and peer pulls count as syncs.

An automatic build uses the background share of the processor, 25% of the
cores by default, while a build you start uses the interactive share, 50%.
**Settings → Performance → CPU & memory → Processor use** sets both; see below.

### After a restart

The queue survives a restart. PSF Guard keeps a job journal beside the
database registry (`<registry>.jobs.json`), rewritten a few seconds after the
queue changes and once more when the server stops cleanly (Ctrl+C, SIGTERM,
or quitting the desktop app). It holds stack and color builds and processing
runs queued or running, in the order they would run, automatic refreshes
still settling with their due times, and the WBPP line. A stopping server
asks every build to stop and waits for it: a running build checkpoints the
frames it has integrated, and the journal keeps it to resume. A running
RC-Astro tool is killed rather than waited for; see
[Processing runs wait in the build line](#processing-runs-wait-in-the-build-line).

On start PSF Guard puts them back before the automatic scheduler may start
anything:

- Each stack build and color composition, including one still being
  prepared when the server stopped, goes back in its place in the queue
  under the ID it had, so a page
  left open finds it on its next poll. The server does not wait to prepare
  them before it starts: each is prepared again from the catalog as it is
  now, in the background, as a build you start is. One whose database is
  gone is skipped with a note in the log. One that finished before the
  restart shows its finished stack; a forced rebuild still runs. One that
  cannot be prepared yet, because its disk is not mounted, is retried every
  minute for half an hour and keeps its place meanwhile.
- A build cut off part way resumes from its checkpoint where it can. A build
  cut off by two crashes or killed processes in a row is not started a third
  time, since it is the likelier cause of them. A clean stop does not count.
- A processing run comes back in its place in the line, under the request
  that asked for it, so a page left open finds it on its next poll. One whose
  database or stack is gone, or whose stack was rebuilt, is dropped with a
  note in the log. Its RC-Astro chain resumes after its last finished step.
  A run cut off by two restarts in a row, clean stops included, is not
  started a third time.
- A build you adopted from the automatic refresh comes back as yours.
- Settling refreshes keep their due times, or run at once if those passed.
- Waiting WBPP runs keep their order. A WBPP run the restart cut off is not
  started again on its own, because it would begin from nothing after every
  restart: its database shows it as stopped by the restart, to start again
  when you are ready. If its PixInsight outlived the server, nothing else
  starts in PixInsight until that process ends.

With automatic previews on, every database is also checked once after the
usual settling delay, so frames that arrived while the server was down still
reach their stacks; a check that finds nothing new starts nothing. One entry
the journal can no longer read, after an upgrade, is dropped on its own. A
server without a registry keeps no journal.

## Processor use

**Settings → Performance → CPU & memory → Processor use** sets how many cores each kind of work
may use, as a share of the logical cores:

- **Interactive work**: stack builds you start, quality scans, and previews
  being looked at. Default 50%, or the server config's `scan_worker_ratio`.
- **Background work**: automatic stack refreshes, preview pre-generation, and
  quality backfill. Default 25%, or `background_worker_ratio`.

Each share is a limit for all such work together, not for each job. Jobs
running at once draw their workers from the same budget: a stack refresh,
a quality backfill in every database and preview pre-generation split the
background share between them, and a build you start shares the other with
the previews you look at meanwhile. A job takes what is free when it starts
and gives it back when it ends. It never waits for workers: one that starts
while the budget is spent runs on one. Interactive work also pauses
background work, as before.

The limit covers Seiza's own threads too. Seiza splits debayering,
stretching, star detection and stacking across the threads of the pool it
runs in, so each job runs it in a pool of the workers it took, and a
background preview no longer spreads over every core. Previews you look at
and requests such as a plate solve, a star list or a PSF view still use every
core, since background work pauses while they run. RC-Astro's tools are
programs of their own and choose their own threads.

A share chosen here is kept in the registry and wins over the config file;
**Use the default** goes back to the file's value. A change applies to work
that starts after it. Memory can lower the count further: a pool never holds
more frames than half the free memory allows. `GET` and `PUT
/api/settings/workers` read and set the shares; `null` means the default.

### Adjust the processing memory budget

Open **Settings → Performance → CPU & memory → Processing memory** and change **Memory budget**.
Release the slider or press Enter to save; moving focus also saves.
The limit starts at 50% and can be set from 5% to 100%. The panel shows the
current budget in GiB. macOS uses installed physical memory; Linux and Windows
use currently available memory. A higher budget allows larger jobs and leaves
less room for other work. Changes apply to new jobs.

When a color composition or stretch exceeds the budget, the error shows its
estimated memory, the budget and the measured memory, with this Settings path.
Change the budget if the server can use more memory, or use smaller input images.
The estimate is a planning limit, rather than a reservation of memory.

A color composition keeps every source channel in memory until it writes the
result, and runs its steps one after another. Its estimate is 4 bytes per
reference pixel for each channel, plus the largest step: the composition
itself, input deconvolution, continuum subtraction, RC-Astro on the input or
color channels, or star replacement. When an RC-Astro tool such as
StarXTerminator runs on this server, the estimate also includes the tool's own
process, about 48 bytes per sample of the image it processes. A tool whose
result is cached is not counted, nor one that a connected worker would claim
when the composition starts: a worker with the same tool and version,
licensed. A worker that disconnects later sends the step back to this server.
To lower a large star-replacement estimate, add a worker in
**Settings › Workers**. The
server log shows each estimate and its largest step, for example
`22566 MiB estimated, 264 bytes a pixel for 6 channel(s) of 89631126 pixels;
largest step: star replacement`.

The choice is saved on the server for every database. **Use the default memory
budget** restores `[server].memory_budget_fraction` from the TOML config, or 0.5
when omitted. `GET /api/settings/workers` returns the effective/default fractions,
`available_memory_bytes` and `memory_basis`. For `PUT`, a missing memory field
preserves the current budget, and `null` restores the configured default.

## Cached results

PSF Guard remembers the last successful preview for every target/channel in the
project cache and restores those cards after navigation, page reload, or server
restart. Each card retains the exact input image IDs and scheduler grades used
to build it. PSF Guard hides previews built by an older orientation rule; build
each channel once to replace them. The card is marked **Out of date**—without
hiding the usable older preview—when the current filter/selection changes the
image set, an image is
accepted/rejected/pended, or the **Accepted only** policy changes. A failed
rebuild never replaces the last successful result.

## Disk use

Each database keeps its generated files below three folders, one slug folder
in each:

| Folder | Holds | Set with |
|---|---|---|
| Cache | image previews, star lists, plate solves, other per-image results | `--cache-dir`, `[cache] directory` |
| Stacks | stacks, color previews, WBPP stacks, saved processing, WBPP runs | `--stack-dir`, `[cache] stack_directory` |
| Calibration masters | masters built from calibration frames | `--calibration-dir`, `[cache] calibration_directory` |

Stacks and masters go in the cache unless something sets their own folder.
The command line wins over the config file. A folder neither sets can be
chosen in Settings → **Storage & backups** → **Folders & limits** → **Folders**, in the desktop
app too; Settings shows a fixed folder but cannot change it. Choosing
folders needs database management.

A folder saved in Settings takes effect at the next full start, which moves
the files there first. Saving records each move, from the folder in use to the
new one, as `storage.moves` in the settings file. Before the databases open,
PSF Guard renames each file, or, on another file system, copies it into a
`.partial` folder that is renamed into place before the original is removed.
Copies keep file times, which the disk limit reads. Folders merge: a file
already at the target with the same size and time counts as moved, so a start
that stops halfway finishes the move the next time. A file that differs is a
conflict. A folder whose move fails is moved back, PSF Guard keeps using it,
**Folders** says why, and the move is tried again at the next start. A folder
that holds another of the three is never carried along with it, and Settings
refuses folders that sit one inside another. Calibration master records in
the catalog follow their files, so masters are not built again. A large move
delays the start, and PSF Guard logs each folder it moves.

Only Settings moves files. A folder changed on the command line or in the
config file is used as it is, and its old files stay where they were. In the
desktop app, **Restart now** restarts the whole app, because a server
restarted inside a running app could still have the old server writing; such
a restart keeps the old folders until the next full start.

Settings → **Storage & backups** → **Folders & limits** → **Disk use** shows every volume the three folders sit
on: how full it is, which folders and databases it holds, and how much of it
is previews, stacks and masters. Each volume is headed by the folder that
holds all its storage folders, such as the cache folder. Each database keeps
its files in a folder of its own inside, named for the database's slug.

**Volume usage limit** (90% by default) is the highest share of the
whole volume, other files included, that may be used, as `df` counts it. Limits
accept every whole percentage from 0% through 100%. The limit applies to all
three folders unless **Separate limits for stacks and
calibration masters** gives those two their own. A volume holding more than
one folder uses the lowest of their limits. Edit the limits and folders, then
click **Save storage settings** to apply them. Cache, stack, and calibration
folder changes take effect after a restart; WBPP folder changes apply to new runs.

Every five minutes, and right after a limit is changed, PSF Guard reads each
volume. When one is over its limit it deletes only what lives on that volume.
First go image previews, annotated previews and star lists from caches there,
least recently viewed first, until the volume is two points under, sparing
any viewed in the last quarter hour (viewing a cached preview or star list
marks it as used, every few minutes at most). If that is not enough it
deletes resume checkpoints a day old or more from stack folders there. A full
stack volume never deletes previews from a cache on another disk. Last, and
only while no build runs and when it would bring the volume back under, it
deletes calibration masters from master folders there that nobody used for a
week, least recently used first, those no stack uses before those one does.
A master the catalog does not record, or whose frames are gone, is never
deleted: it could not be built again. Changing a limit in Settings checks the
volumes at once but leaves masters to the next regular pass. Stacks, color previews and WBPP stacks are never
deleted: they take minutes to hours to make, while a preview comes back the
next time someone opens the image and a master is built again from its
frames. PSF Guard records use itself because many mounts, NFS among them, do
not record reads.

Background preview pre-generation checks disk use before each batch and stops
when use reaches two percentage points below the limit. A batch already
rendering can exceed that threshold; the next cleanup may delete those previews.
On a volume shared with stacks or calibration masters, pre-generation uses the
lowest configured limit. Previews someone opens are still made. A volume still over the
limit once nothing more may go is reported in red. The sizes in Settings are
measured at most hourly, and after a cull. On a file system that keeps snapshots,
deleted previews free no space until the snapshot goes, so each pass culls
further until none are left. 100%
turns culling off. Changing the limit needs database management.

To give stacks more room, put the stack folder on a larger volume, such as a
network share, and keep the cache on a fast local disk.

WBPP work folders have their own path, percentage limit, and intermediate/master
retention policy under **Settings → Storage & backups → Folders & limits**. WBPP uses the same **Limits**,
**Folders**, and **Save storage settings** action as the other storage options. See
[Manage WBPP storage](WBPP.md#manage-wbpp-storage).

## Inspect calibration masters

Choose **Masters** on a completed mono or color stack to inspect the bias,
dark, dark-flat, and flat files recorded for that result. The picker lists
each master once and shows the sessions and color channels that used it,
including fitted pedestal values. Source counts and rejection or star-masking
statistics appear when their calibration catalog records remain available.

The inspector provides pan, zoom, native-size inspection, and display-only
midtone and shadow controls. It preserves floating-point flat detail and the
original sensor grid: CFA masters are not debayered, rotated, or registered.
Already-RGB masters retain their color channels. **FITS** downloads the cached
master unchanged; display settings never change calibration or the stack.

The **Masters** tab of the
[Calibration page](CALIBRATION_LIBRARY.md#browse-the-library) opens the same
inspector for any master the library recorded, without a stack. From a
stack's inspector, **Open in Calibration** goes to that master there, while
the library still records it.

Inspection reads the completed artifact's recorded master references, not the
current library selection. Color stacks follow their recorded channel
revisions. Missing master files or older stacks without sufficient provenance
are reported explicitly, without rebuilding masters or substituting today's
selection. A changed artifact revision requires reopening the inspector.

## Calibration before registration

Before Seiza registers the reference, PSF Guard matches the light against the
calibration library in the same database. It builds and caches sigma-clipped
masters from two or more matching inputs, then supplies the bias, dark, and
flat masters to Seiza. Raw CFA data is calibrated before debayering.

While masters build, the card and the header queue show the master, Seiza's
stage, and the frame or tile under way, for example *Building master dark ·
integrating frame 5/8*. Seiza reports each step: a bias or dark reads every
frame, rereads the darks it kept when the stray-light screen set some aside,
then reads them again to integrate; a flat reads each frame once and then
combines its scratch file tile by tile. Calibration weighs as much as one pass
over the channel's frames in the bar and in the queue's percent. The number of
masters is not known ahead, so each build fills half of what is left of that
share: the bar only moves forward, and stacking settles the rest.

The card reports the calibration phase, input counts, whether a complete or
partial set was applied, and missing-file or coverage warnings. The stack job
key includes the matched calibration files and their current file
fingerprints. Adding, replacing, or removing a matching frame therefore marks
the prior preview out of date instead of silently reusing it.

PSF Guard does not cross a known camera, dimensions, channel count, binning,
gain, offset, readout mode, or Bayer mismatch. Darks also match exposure and
temperature; flats match filter, telescope, and focal length when those values
exist. It prefers the nearest captures in time and caps each master at 64
inputs. Missing required metadata causes that candidate to abstain rather than
guess.

If no safe set exists, the card says that calibration is absent or incomplete.
PSF Guard never labels an uncalibrated preview as calibrated. See
[Calibration libraries](CALIBRATION_LIBRARY.md) for the full rules.

The panel's **Calibration** control chooses how the next build calibrates:

- **Auto** (the default) applies the safe masters. A flat with no bias or
  dark master is applied only when the light's pedestal can be fitted from
  the lights themselves; otherwise it is held back, because dividing an
  unsubtracted light brightens the vignetted edges.
- **Force on** applies every master that can be built, including the ones
  Auto refuses. The calibration warning still says what to expect.
- **Off** stacks the raw frames without touching the library.

Lights whose calibration session has no dark master keep their hot pixels,
so a spatial impulse filter runs over each of those frames before
integration; the calibration card says which sessions it covered. A session
with a dark master is left to the dark, which subtracts hot pixels with
real measurements. The online pass that admits frames can hold only one
setting for the whole group, so it filters only when no session has a dark;
the final integration that produces the stack decides per session.

The choice is remembered across reloads, becomes part of the stack job key,
and a finished preview built under a different mode is marked out of date.
Source-frame searches re-create the stack's own mode, whatever the control
says now.

Each channel card carries its own smaller select that can override the
panel-wide choice for that target and filter alone — one channel with a bad
flat can stack raw while the rest calibrate. "Project" follows the
panel-wide control; the override is remembered per database, project, and
channel, and staleness is judged against the mode the channel actually
stacks under.

## Frame selection and admission

PSF Guard owns project policy; Seiza owns image registration and integration.
Before handing frames to Seiza, PSF Guard excludes:

1. images marked Rejected in the catalog;
2. Pending images when **Accepted only** is enabled; and
3. images for which the current sequence analysis has a `regrade_reason`,
   including confirmed cloud/obstruction, off-target, tracking-loss, and
   corroborated no-solve decisions; and
4. when **Leave out lights that can't be calibrated** is on (Settings ›
   Calibration › Stacks and exports, off by default) and calibration is
   on or automatic, images the library cannot calibrate properly: no
   matching flat, no bias or dark,
   or flats past the age limit,
   each only where the library holds that kind for the sensor (see
   [Lights that cannot be calibrated](CALIBRATION_LIBRARY.md#lights-that-cannot-be-calibrated)).
   They are left out before the reference is chosen, and the card counts
   them under **can't calibrate**.

The server log lists each frame a build leaves out, once as each group
starts, and each frame Seiza rejects or cannot read, with the reason. The
desktop app writes that log to a file; see the README's desktop install
section.

That analysis runs with the caller's scoring preferences (penalty scales and
reject limits), so stack exclusion agrees with every other scoring surface:
a satellite penalty of 0% keeps trailed frames in the stack, and a frame
over Max HFR stays out. Each artifact records those preferences;
changing them marks the existing preview out of date and gives the rebuild a
separate cache identity.

The reference is the frame the stacking method picks: Seiza's choice by
default, or the highest-scoring remaining frame. It stays fixed. The other
eligible frames are offered to Seiza in acquisition order. Seiza decodes the
linear FITS samples, debayers when required, normalizes as the method says,
registers each source to the reference, applies its overlap/RMS/scale/rotation
admission gates, and accumulates accepted samples with online delta-sigma
rejection.

Before publishing a stack with at least three admitted frames, PSF Guard
reintegrates them with Seiza's three-pass, leave-one-out rejection, unless the
method is Draft. Each sample
is tested against the other frames, so a bright satellite or aircraft trail
in the reference or early warm-up frames is no longer permanently admitted.
Small-sample predictive thresholds avoid excessive rejection of ordinary
noise in shallow stacks. Pixels with fewer than three finite observations
are averaged without rejection. Several overlapping transients at the same
pixel can still mask one another; this is not a guarantee that every trail
will disappear, and quality-based frame exclusion still applies.

The final passes repeat calibration, cosmetic correction, debayering,
normalization, and resampling using each frame's saved registration mapping.
Progress shows the pass and frame, and logs report the rejected sample count.
Changing or removing a source while the build runs fails the build rather
than publishing a mixed-source result. Stop retains the online checkpoint;
the next build restarts final rejection. The signal-to-noise depth chart still
describes the online intermediate stacks, not the final rejected image.
Older cached previews are rebuilt under the new pipeline version.

Expand **Frame decisions** to audit what happened. Each result retains the
PSF Guard quality score and disposition. Accepted frames also report matched
stars, registration RMS, registration drift, overlap, and integrated-sample
fraction; excluded or rejected frames retain their reason.

Choose **Inspect full size** to open the native-resolution integration in the
same full-window viewer as individual images: the stack on the left, and a
sidebar on the right. The sidebar holds the stack's details and every FITS its
card offers, its **Sky context**, the artifact search, the shortcuts and the
view controls. It uses the same controls as individual images: scroll to zoom,
drag to pan, **F** or **0** to fit, and **1** for one image pixel per screen
pixel. The full-size stretched PNG is loaded only when the inspector is
opened, so the project grid continues to use the smaller screen preview.

The image viewer's tools work on the stack's linear FITS, as they work on a
frame:

- **Sky context** plate-solves the stack's own pixels. Choose **Solve field**,
  or press **O**. The solve starts from a solved frame's position carried onto
  the stack's grid, or from the reference frame's pointing and pixel scale. It
  is kept for that stack until it is rebuilt. Once it is solved, the panel
  lists the objects in the field, and **Show sky overlay** (**O**) draws them
  over the stack.
- **S** marks the stack's stars with their HFR, and **P** shows its PSF view.
  Each takes the stack's place until it is turned off. While either is shown,
  the artifact search is off.

To measure the stack, turn on **Value** or **RA/Dec** under the zoom buttons,
or press **M** or **R**, then point at the stack. A box beside the pointer
shows the pixel's position and its linear value in the FITS on screen: the
processed image after deconvolution or RC-Astro, and one value for each
channel of a color stack. RA/Dec comes from the stack's own solve once there
is one, and until then from the plate solution of its reference frame, or of
any integrated frame, carried onto the stack's grid. When neither the stack
nor any integrated frame is solved, RA/Dec is disabled. The image viewer uses
the same settings.

![The native-resolution stack in the full-window viewer, with its linear value and RA/Dec beside the pointer](stack-preview-inspection.png)

Choose **Download linear FITS** on the card or in the inspector to retrieve the
full-resolution floating-point integration from the cache. The FITS is
unstretched and contains the stack's WCS, Seiza's accepted/rejected frame
counters, the reference frame's camera (`INSTRUME`) and the
[filters set for its rig](CALIBRATION_LIBRARY.md#filters) (`LRGBFILT` and
`NBFILT`), making it suitable for inspection or as an input to a separate
processing workflow. A stack built before PSF Guard recorded the camera and
the filters gains them when you rebuild it.

Processing results have compact **Download … FITS** controls with a download
icon. Each label identifies the processed image, starless image, stars, or
continuum result that the file contains.

![Compact FITS download controls in processing results](images/stack-fits-downloads-desktop.png)

![Frame-by-frame stack admission details](stack-preview-decisions.png)

## Find a stack artifact in its source frames

A stack can make a satellite trail, reflection, hot region, or other local
defect easier to see. Open **Inspect full size**, choose **Find source
artifact**, and drag a box around the suspect area. **Search this region**
starts a background job that maps the same sky area back into every integrated
source frame.

PSF Guard calibrates and prepares each source as it did for the stack, applies
the retained source-to-stack registration and normalization, and compares the
aligned crops against their per-pixel median. Results rank unusually bright or
dark crops within each filter. For a result that separates from its peers, PSF
Guard also checks the changed pixels' shape. It can label a broad dark patch as
a dust-shadow candidate, a hollow round patch as a ring or donut candidate, a
thin feature as trail-like, or a small feature as a compact spot. Each result
shows its crop, capture time, deviation strength, changed-pixel fraction, shape
label, and a link to the full source image. Color-preview searches also apply
the retained channel-to-color registration, so the selected area maps through
both registration steps.
Every integrated frame contributes to the comparison. For a large stack, the
result panel keeps the 50 strongest crops per filter instead of creating and
loading an unbounded list of preview images.

The search is evidence for review, not a grade. **Strong**, **possible**, and
**low** describe how far one crop differs from the other crops in that small
area. Shape labels describe geometry, not a proven cause: a dust-shadow
candidate may instead be a cloud edge or obstruction, and a ring may instead
be a reflection. Low-evidence results stay unclassified. The search never
accepts or rejects an image. It cannot isolate a defect that appears in the
same registered place in every source because that defect becomes part of the
peer baseline. At least three integrated frames are needed for a filter. A
color search skips a channel that has fewer than three inputs and says why. A
region must measure at least 8 pixels on each side; dragging past 512 stops the
box at 512 rather than clearing it, keeping the corner the drag started from.

![A selected stack region ranked across three real source frames](stack-artifact-finder.png)

This real three-frame M44 check finds no source that clearly separates from
its peers. PSF Guard keeps the ranked crops visible and labels each result
**low** instead of inventing a culprit.

Stacks made before this feature lack the retained frame mappings and source
fingerprints. Rebuild the mono stacks and color preview once before searching
them. PSF Guard also asks for a rebuild if a source file, calibration choice,
channel stack, or color registration changed after the displayed preview was
built.

## Reversible view processing

Expand **View processing** on any mono stack card to configure its optional
linear restoration and display rendering. **Apply processing** reads the cached
FITS and renders both the grid and full-resolution inspection PNGs. The source
stack is never rewritten. **Revert processing** immediately returns the card,
inspector, and FITS download to the original integration.

**Deconvolution is off by default.** When enabled, PSF Guard uses
`seiza-deconvolution` before display normalization and stretching. Supply the
measured unsaturated-star FWHM in pixels, then tune the conservative damped
Richardson–Lucy iteration count, restored-image blend, noise damping, and
per-iteration correction limit. The defaults—3.1 px, four iterations, 35%
blend, 0.001 noise fraction, and 2× correction limit—are only populated after
the checkbox is enabled. Inspect bright stars at full resolution for ringing;
this is a circular, spatially invariant Gaussian PSF model, not blind or
spatially varying deconvolution.

An enabled restoration creates its own content-addressed linear FITS with WCS
and observation metadata preserved plus `SEIZADC`, `DCFWHM`, `DCITER`,
`DCAMT`, `DCNOISE`, and `DCMAXCOR` provenance cards. While that variant is
active, the full-size inspector downloads the deconvolved FITS. Turning the
processing off returns to the original cached stack FITS.
Changing only the display stretch reuses the same restored FITS. Its cache key
depends on the source revision, restoration settings, and Seiza algorithm
version, not the display model.

**RC-Astro tools are offered when the server has them.** With RC-Astro's
standalone `rc-astro` CLI installed (and licensed), **View processing** adds
an **RC-Astro tools** card offering BlurXTerminator, NoiseXTerminator, and
StarXTerminator on the linear stack, after deconvolution and before the
stretch. The controls are built from each tool's own machine-readable schema
(`rc-astro <tool> --json`), so the knobs track the installed CLI version.
Star removal keeps both halves: the starless image becomes the processed
linear source, the stars image is stored beside it, and the card gains a
**Starless / Stars** switch plus a stars FITS download — each stretched
independently, which is the point: stretch the starless data hard without
bloating stars, then screen the stars back in your processing tool. Results
are content-addressed like deconvolution, keyed by the settings and the
CLI and neural-network model versions, so a tool upgrade rebuilds instead of
serving stale output. Each step of the chain caches under its own identity:
turning NoiseXTerminator on after a BlurXTerminator run, or retuning a later
step, reuses every artifact before the change instead of rerunning the whole
chain. Runs use the tool's saved compute device (GPU where
supported, CPU fallback) and PSF Guard exchanges 32-bit-float FITS
normalized to the unit scale the tools expect, restoring the physical scale
afterward. The exchange file always says `ROWORDER = 'TOP-DOWN'`: rc-astro
reverses the rows of a file without `ROWORDER`, such as a WBPP master, or one
that says `BOTTOM-UP`, and PSF Guard keeps rows in the order they are stored.
A result cached before PSF Guard did this is used again only when its stack
said `TOP-DOWN`; any other runs again.

PSF Guard looks for the CLI in the `PSF_GUARD_RC_ASTRO` environment variable,
then on `PATH`, then in the folders below. A desktop app opened from the
Finder or the Dock, and a service, get a `PATH` without the folders a
terminal adds. On Windows, RC-Astro's installer may not add its folder to
`PATH`. For an install elsewhere, set `PSF_GUARD_RC_ASTRO`, a CLI worker's
`--rc-astro`, or the `rc_astro` key of a worker's settings file.

| System | Folders tried after `PATH` |
|---|---|
| macOS | `/opt/homebrew/bin`, `/usr/local/bin`, `/Applications/RC-Astro/CLI`, `~/Applications/RC-Astro/CLI` |
| Windows | `%ProgramFiles%\RC-Astro\CLI` |
| Linux | `~/.local/bin`, `/usr/local/bin`, `/opt/rc-astro` |

Each tool runs on a connected [worker](REMOTE_WORKERS.md) that offers the
same tool version, or on this server, as **Settings › Performance › Workers › Where work
runs** chooses; a server without rc-astro uses its workers' tools.
`PSF_GUARD_RC_ASTRO=off` hides this server's rc-astro altogether.
`GET /api/tools/rc-astro` reports the tools the UI offers and where they
run.

### Processing steps by category

The steps that run on the linear stack are grouped by what they do, and run
in this order: **Background extraction**, **Sharpening**, **Noise
reduction**, **Star removal**.

- A category with one available provider shows a checkbox with the
  provider's name, such as **RC-Astro BlurXTerminator**. Check it to run
  the step.
- A category with more than one available provider shows a picker: **Off**,
  or one provider.

A provider is available when it is installed and licensed. A provider a
stack already uses also counts, so you can always turn a saved step off.

| Category | Providers |
|---|---|
| **Background extraction** | GraXpert |
| **Sharpening** | BlurXTerminator, or Seiza sharpen model |
| **Noise reduction** | NoiseXTerminator, or Seiza noise model |
| **Star removal** | StarXTerminator |

Seiza also publishes a star removal model. PSF Studio runs it on its own
computer; a PSF Guard server and its workers do not. See
[Remove stars with the Seiza star removal model](../studio/README.md#remove-stars-with-the-seiza-star-removal-model).

A stack uses one provider in each category, so sharpening runs
BlurXTerminator or Seiza's sharpen model, never both, and noise reduction
runs NoiseXTerminator or Seiza's noise model, never both. A category shows
a picker when both of its providers are available, and a checkbox for the
available provider otherwise. A provider that is not installed is listed
under the checkbox or in the picker with the reason, and each Seiza model
has a **Download in Settings** button. An RC-Astro tool that is not licensed and
is the only provider in its category shows a disabled checkbox with the
reason.

Every provider shares one chain: each step caches under its own identity, a
later change reuses the steps before it, and processing setups store the
chain. Setups, views and cached results saved before the categories keep
working and mean the same: a saved NoiseXTerminator step is the
**Noise reduction** choice NoiseXTerminator.

### GraXpert

**GraXpert** is the **Background extraction** provider. GraXpert's AI model
finds the stack's background, and PSF Guard takes the background out before
any other processing step runs. GraXpert is a separate program and needs no
license.

To set it up on the server, or on a [worker](REMOTE_WORKERS.md):

1. Install [GraXpert](https://www.graxpert.com/) on that computer.
2. Open GraXpert, load an image, choose **AI** as the interpolation method
   and run a background extraction once. GraXpert then downloads its
   background model. PSF Guard never downloads the model, and does not
   offer GraXpert until the model is on that computer, for the account PSF
   Guard runs as.
3. Open **Settings › Processing › Processing tools**. **GraXpert** shows
   **Ready**, with GraXpert's version, its model's version and the
   computers that have it. Otherwise it shows **Not installed** and what
   is missing.
4. Open a stack's **View processing** and check **GraXpert** under
   **Background extraction**. In a color preview, each input's processing
   tools offer it too.

| Setting | Range | Default | What it changes |
|---|---|---|---|
| Smoothing | 0 to 1 | 0 | How smooth the background model is. 0 follows the sky most closely. |
| Correct by division | on or off | off | Divides the stack by the model. When it is off, the model is subtracted. Division suits a gradient that scales with the signal, such as vignetting. |

PSF Guard looks for GraXpert in the `PSF_GUARD_GRAXPERT` environment
variable, then on `PATH`, then in the folders below. For an install
elsewhere, set `PSF_GUARD_GRAXPERT`, a CLI worker's `--graxpert`, or the
`graxpert` key of a worker's settings file. `PSF_GUARD_GRAXPERT=off` hides
this server's GraXpert.

| System | Program | GraXpert's models |
|---|---|---|
| macOS | `/Applications/GraXpert.app`, `~/Applications/GraXpert.app` | `~/Library/Application Support/GraXpert/bge-ai-models` |
| Windows | `%ProgramFiles%\GraXpert\GraXpert.exe`, `%LOCALAPPDATA%\Programs\GraXpert\GraXpert.exe` | `%LOCALAPPDATA%\GraXpert\GraXpert\bge-ai-models` |
| Linux | `~/.local/bin/graxpert`, `/usr/local/bin/graxpert`, `/opt/GraXpert/GraXpert` | `~/.local/share/GraXpert/bge-ai-models` |

GraXpert rescales any image it reads so the lowest sample is 0 and the
highest is 1, and clips its own result to that range. PSF Guard therefore
sends the stack on that scale as a 32-bit FITS file, reads back only the
background model, and takes the model out on the stack's own scale:
subtracted with its mean added back, or divided out with its mean
multiplied back, as GraXpert itself does. No sample of the stack is
clipped. A result is cached by the stack, GraXpert's version, its model's
version and the settings, so a change to a later step does not run
GraXpert again.

On three 6248 by 4176 stacks of M 27 (red, green, blue), the medians of 64
patches of sky around the nebula spread over 5.7, 7.8 and 11.8 ADU before
correction. They spread over 2.2, 2.9 and 4.7 ADU after GraXpert 3.1.0rc2
with its background model 1.0.1 at Smoothing 0, and Smoothing 0.5 changed
that by under 0.1 ADU. On the same patches the automatic surface left 1.9,
4.4 and 4.8 ADU and Multiscale at its defaults 1.8, 1.9 and 3.1 ADU. The
patches are the two outer rings of a ten by ten grid, each 261 pixels wide,
which leaves out the 36 patches in the middle, where the nebula is; the
figures under **Surface model** come from another choice of patches.
GraXpert took about nine seconds for each stack on an Apple M-series
computer.

In a color preview, use GraXpert on the inputs or the preview's own
**Background extraction** (see [Color previews from channel
stacks](#color-previews-from-channel-stacks)), not both: the second finds
little left to remove and can still shift each channel's sky level.
GraXpert is not offered under **Processing on the color channels
together**. Running GraXpert writes GraXpert's own `preferences.json`, as
any run of its command line does.

### Seiza's noise model

**Seiza noise model** is a **Noise reduction** provider that needs no
RC-Astro license. It runs Seiza's learned noise model on the linear stack.

PSF Guard does not ship the model or ONNX Runtime, the library that runs it,
and never downloads them by itself. To install them on the server:

1. Open **Settings › Processing › Processing tools**. **Settings › Storage &
   backups › Reference catalogs** links there too.
2. Click **Download ONNX Runtime and the noise model**. PSF Guard
   downloads Microsoft's ONNX Runtime archive and checks it against a
   SHA-256 pinned in PSF Guard, then
   downloads Seiza's latest published noise model, which Seiza verifies.
   The archive comes from PSF Guard's copy of Microsoft's release,
   [onnxruntime-1.31.1](https://github.com/theatrus/psf-guard/releases/tag/onnxruntime-1.31.1),
   or from Microsoft's release when the copy cannot be reached.
   The job line shows the download, and **Stop download** ends it; a part
   that was not finished is not installed. Each ONNX Runtime download goes
   to a folder of its own, and PSF Guard switches to it once it is whole,
   so a download never disturbs the ONNX Runtime in use.
3. Open a stack's **View processing** and turn on **Seiza noise model**
   under **Noise reduction**: a checkbox when it is the only provider
   there, a choice in the picker when NoiseXTerminator is ready too.

The PSF Guard desktop app for a Mac with Apple silicon includes ONNX
Runtime. **ONNX Runtime** then shows **Inside the PSF Guard app**, with no
download and no **ONNX Runtime path**: macOS lets the app load only the
library inside it. Click **Download** beside **Seiza noise model** to
install the model.

**Download** beside **ONNX Runtime** or **Seiza noise model** fetches that
part alone, and **Update** fetches the latest model again. To use an ONNX
Runtime you installed yourself, enter its library file or its folder in
**ONNX Runtime path** and click **Save path**; PSF Guard then offers no ONNX
Runtime download. This is the only way on a computer PSF Guard has no
download for, such as a Mac with an Intel processor. ONNX Runtime must be
1.17 or later. PSF Guard opens ONNX Runtime once: after you change the path
of an ONNX Runtime that has already run, restart PSF Guard. You can also run
`psf-guard-cli noise-model download` on the server computer, as the account
the server runs as. The downloads go to `noise-model` in PSF Guard's data
folder for that account, and take about 600 MB; set
`PSF_GUARD_NOISE_MODEL_DIR` to use another folder, such as a volume a
container keeps.

Set how much of the noise the model finds is removed, each from 0 to 1:

- **Grain** is the pixel-scale noise. The default is 0.7.
- **Mottle** is the wider blotches. The default is 0.9.

Until the model is installed, the picker lists it as not installed and the
card offers **Download in Settings**. When **Processing steps** in
**Settings › Performance › Workers** is set to **Workers only**, the server
does not run the step even with the model installed. **Processing tools**
then lists **Seiza noise model** as **Not used**, explains why, and offers
**Open Workers**. Choose **Workers first** to let the server run it while
no worker that has the model is connected. A saved setup or view that uses it
keeps its settings, and applying it fails with a message that explains where
to download the model.

The step's cache identity includes the two amounts, the model (by the hash
of its card), Seiza's model output version, the backend, the precision and
the ONNX Runtime version. A new model, backend or ONNX Runtime runs the
step again, and so does a change to
**Grain** or **Mottle**. The processed FITS carries a `SEIZAMDL` card with
the model's name.

The model runs on the CPU on Linux and Windows, where it is slow on a large
stack: plan for tens of minutes on a 60-megapixel stack. On a Mac with
Apple silicon it runs on the GPU through Core ML, unless **Use the GPU** is
off in **Settings › Performance › GPU**. The step runs on this server or on
a connected [worker](REMOTE_WORKERS.md) that has the same model, as
**Processing steps** under **Where work runs** chooses. On this server
a run you start uses the processor share of the job that waits for it. An
automatic run, such as a re-apply after a rebuild, pauses between tiles
while your own work runs, and gives up this server's worker when you apply
a step that needs it; it then starts again from the beginning.

#### Run the models on the GPU and Neural Engine together

On a Mac with Apple silicon, PSF Guard can run the noise model and the
sharpen model on the GPU and the Neural Engine at once, each over a share
of the stack's tiles. This is faster than the GPU alone.

1. Open **Settings › Processing › Processing tools**.
2. Turn on **Use the GPU and Neural Engine together**. The checkbox is
   shown once ONNX Runtime is installed on a server that has both engines,
   to a person who may manage the server.

PSF Guard uses both engines for the next step that runs a model. Before you
turn the setting on, consider the following:

- The Neural Engine computes in 16-bit floats. Bright star cores can differ
  by about 1% from a run on the GPU alone.
- Seiza shares the tiles between the two engines each time a model opens,
  so two runs of one step can differ in the same small way.
- The backend is part of a step's cache identity, so processing steps that
  use a model run again after you change the setting.
- The setting has no effect while **Use the GPU** is off: the models then
  run on the CPU.

The setting applies to this server's own runs. A worker has its own; see
[Noise model on a worker](REMOTE_WORKERS.md#noise-model-on-a-worker).

### Seiza's sharpen model

**Seiza sharpen model** is a **Sharpening** provider that needs no RC-Astro
license. It runs Seiza's learned sharpen model on the linear stack: the
model measures the stack's stars, makes each star narrower, and sharpens
the detail between the stars.

The sharpen model runs through the same ONNX Runtime as the noise model.
PSF Guard does not ship it and never downloads it by itself. To install it
on the server:

1. Open **Settings › Processing › Processing tools**.
2. If **ONNX Runtime** shows **Not installed**, click **Download** beside
   it, or set **ONNX Runtime path**, as for
   [Seiza's noise model](#seizas-noise-model).
3. Click **Download** beside **Seiza sharpen model**. PSF Guard downloads
   Seiza's latest published sharpen model, about 1 GB, which Seiza
   verifies. The job line shows the download, and **Stop download** ends
   it. **Update** fetches the latest model again.
4. Open a stack's **View processing** and choose **Seiza sharpen model**
   under **Sharpening**: a checkbox when it is the only provider there, a
   choice in the picker when BlurXTerminator is ready too.

You can also run `psf-guard-cli noise-model download --sharpen-model` on
the server computer, as the account the server runs as. The sharpen model
goes to the same `noise-model` folder as the noise model.

The step has four settings:

- **Stars** is the share of its width each star is brought to. 1 leaves
  the stars as they are, and a smaller share makes them narrower. The
  default is the model's own, 0.46 for the first published model.
- **Detail** is the same share for everything that is not a star. The
  default is the model's own, 0.35 for the first published model.
- **Hold back fine noise** holds back the finest changes, under 2 pixels,
  where they are below the stack's noise. 0, the default, keeps every
  change; a larger value holds back more.
- **Hold back broad noise** does the same for changes between 4 and 16
  pixels.

**Stars** and **Detail** go no lower than the sharpest share the model was
trained for, 0.25 for the first published model.

The sharpen model needs stars to measure. On a stack with too few stars,
such as one whose stars were removed, the step fails with a message that
it could not measure the stars. Sharpening runs before star removal in a
chain, so a chain with both sharpens first.

The step's cache identity includes the four settings, the model (by the
hash of its card), Seiza's model output version, the backend, the precision
and the ONNX Runtime version. A new model, backend or ONNX Runtime runs
the step again, and so does a change to a setting. The processed FITS
carries the model's name in a `SEIZAMDL` card, and a chain that also ran
the noise model carries that model's name in `SEIZAMD2`.

The sharpen model runs where the noise model runs: on the CPU on Linux and
Windows, on the GPU through Core ML on a Mac with Apple silicon unless
**Use the GPU** is off, and on this server or a connected
[worker](REMOTE_WORKERS.md) that has the same sharpen model. On a Mac with
Apple silicon, a 26-megapixel stack takes about two minutes. The step
shows 0% for about the first minute of that, while the model measures the
stack's stars before it sharpens the first tile. **Workers only**, a
missing model, and a saved setup that uses the model behave as they do for
the noise model.

A sharpened star is narrower and brighter at its middle, so the middle of
a bright star can rise above the brightest value the stack had before.

**Processing tools** also has **Check license** for this server's
rc-astro. It asks RC-Astro, online, for the account this computer is
registered to and each product's state, and shows RC-Astro's own messages.
PSF Guard runs it only when you click, and does not activate or deactivate
anything. See [Check a worker's RC-Astro
license](REMOTE_WORKERS.md#check-a-workers-rc-astro-license) for how to
read the report.

`GET /api/tools/processing` lists every provider with its state: ready, not
licensed or not installed, the reason, its version and where it runs. It
also reports what the server has installed for Seiza's model. `GET
/api/tools/rc-astro` gives the same answer.

A chain takes minutes on CPU. Every **Apply processing** — a stretch,
deconvolution or RC-Astro chain — runs on the server as a *processing run*,
detached from the request that started it. The request waits up to five
seconds for the result, so a plain stretch usually answers at once; past that,
or when the run has to wait for the stack worker, it answers `202 Accepted`
and the client re-sends the same request until the result is ready. No
reverse-proxy timeout can kill the run, and identical concurrent requests
join the same computation instead of duplicating it. A run that stays
completely silent for ten minutes is killed (a first run downloads ML models;
run `rc-astro download-models` once ahead of time). Unused chain results are
swept after two weeks. A selected view or current color preview keeps the
RC-Astro artifacts it still needs.

The controls expose Seiza's identity, explicit linear, asinh,
percentile-asinh, MTF, Generalized Hyperbolic Stretch (GHS), Auto-MTF, median
anchor, layered, and layered HDR models. Auto-MTF with PSF Guard's established target median and
shadow clipping is the default for linear mono-stack artifacts: a stack with
no processing applied is drawn with it.

A stretch you add starts as **Layered, HDR**, as in PSF Studio. **View
processing** on a stack with no processing applied opens with Layered, HDR
selected; the stack changes when you click **Apply processing**. In a color
build's processing stack, **Add stage** on an input with no stretch stage
adds a Layered, HDR stage. **Add stage** after another stage, and on **RGB
output**, adds an Auto MTF stage, because a layered stretch is made for a
linear stack. Stretches and setups you have saved are not changed, and the
built-in **Default** Color setup keeps one Auto MTF stage per input.

When you choose a model, its settings start at the same values as a new
stretch of that kind in PSF Studio: **Asinh** and **Percentile asinh** at a
strength of 50, with the percentiles at 0.001 and 0.999; **MTF** at a
midtone of 0.25; and **Generalized hyperbolic** at a local intensity of 4
and a symmetry point of 0.2. A stretch you have already saved keeps its
values.

**Median anchor** places the background median exactly on **Target median**
(0.25 by default) with one closed-form curve. Its black point sits
**Black point σ** robust sigmas below the median, with the noise measured from
the darker half of the image so stars do not move it; turn **Clip black** off to
use the image minimum instead. **Curves boost** (0–0.9) lifts the tones above
the target, **Highlight compression** (0–1) softly lowers the tones above its
**Knee** to keep star cores and bright structure from saturating, and
**Normalize** brings the brightest sample to white.

**Layered** applies the median anchor curve to luminance and treats large
structure and fine detail apart. **Target background** (0.15 by default) sets
where the background median lands. **Aggressiveness** (0–1) moves the black
point from 6 robust sigmas below the median at 0 to 1.5 at 1. **Faint
light** (0–1, 0.5 to start) brings out faint light where nebulosity or a
galaxy fills the frame. It reads the background from the darkest areas
instead of the whole frame; 0 turns it off, as in stretches you have already
saved. **Contrast recovery** (0–1) keeps more local contrast on bright structure, which the
global curve would otherwise flatten; **Scale (px)** sets the size, in stack
pixels, that separates structure from detail. **Dynamic range compression**
(0–1) lowers star cores without dimming broad nebulosity. Color follows
luminance, so the stage shows no **Color** choice and keeps the stack's color
balance: calibrate color first, or a cast stays in the result. On color
stages, **Saturation** boosts color without changing hue or brightness;
**Saturation boost** favors weakly colored pixels, and **Lightness mask**
keeps dark background noise from gaining color.

**Layered, HDR** is the layered stretch with a compression of bright cores
in place of **Dynamic range compression**. **Background** (0.15 to start)
is the brightness the sky's median is stretched to. **Black point** (0–1)
sets how close to the sky the black point is: 6 robust sigmas below the
sky's median at 0, and 1.5 at 1. **Faint light** (0–1, 0.5 to start) works
as for Layered. **Contrast** (0–1) keeps more local
contrast on bright structure. **Knee** (0.75 to start) is the brightness
above which the curve rolls off toward white. **Core compression** (0–1,
0.7 to start) lowers the broad brightness of a bright core, such as a
galaxy's center, and keeps the detail in it; 0 compresses nothing. **Core
from, σ** (100 to start) is how far above the sky the compression starts,
in robust sigmas of the sky's noise. **Core size, px** (12 to start) is the
size of the structure that is compressed: about a third of the bright
object's radius. **Sky floor** (0–0.5) is the stretched level drawn as
black; 0 keeps every level. Color follows luminance, as for Layered, so
the stage shows no **Color** choice.

PSF Guard's previews and color builds are SDR pictures. PSF Studio draws
Layered, HDR above SDR white when a picture's HDR is on; PSF Guard runs the
same model with no headroom, so the brightest structure rolls off to white.
The model keeps the headroom it was saved with, for PSF Studio.

When red, green and blue share one layered or Layered, HDR stage, PSF Guard
stretches them together after color calibration. If that calibration cannot
run, the build fails with Seiza's message that a layered stretch needs
linked channels; give the channels another stretch or fix the calibration.

Explicit black, white, shadow, and highlight points use normalized zero–one
display units. PSF Guard maps a robust 0.1%–99.9% range from linear FITS into
that domain before invoking Seiza. After an application, the card shows the raw
source range, median, and normalization bounds so the transform remains
inspectable.

Applied PNG variants are content-addressed by the source artifact revision,
restoration artifact, stretch configuration, robust-normalization policy, and
Seiza processing versions. Reapplying the same settings reuses the cached PNG
pair. Stretch edits also reuse a matching processed linear FITS. The server
remembers the active selection and its complete processing request for that
exact stack revision. Reloading restores the cached image, tool/model versions,
and editor settings without rerunning the tools. **Revert processing** clears
that selection across reloads. Rebuilding the source stack starts a new
selection; it never silently applies the old result to changed pixels.

![Opt-in Seiza deconvolution and display stretch controls applied to a real M44 stack preview](stack-preview-stretch.png)

### Processing runs wait in the build line

A channel card's **Apply processing** starts a processing run on the same
worker as stack builds, so it joins the build queue. Color compositions that
need new deconvolution or RC-Astro results also use this worker; short color
compositions can run alongside it. While a channel-processing run waits,
**Apply processing** shows which job is using the worker — `Waiting for the
stack build of M44 · Ha to finish`, `Waiting for the color composition of M44
· RGB to finish`, or `Waiting for BlurXTerminator on M44 · G to finish` — and
how many runs are ahead of it. Once it runs, the button shows the step under
way and, while an RC-Astro tool works, the chain's share done:
`Applying… 42% · BlurXTerminator`. The server log says when a run queues,
when it starts and how long it waited, and when it finishes.

The run continues on the server when you leave **Stacks**. When you return
while it waits or runs, the channel's card shows the same progress on
**Apply processing**, which stays disabled until the run ends; then the card
shows the result. A run the server re-applies after a stack refresh shows on
the card's reprocessing line instead (see Re-apply processing when a stack
refreshes).

The header's background jobs chip counts processing runs and lists them
beside builds: what the run does (`BlurXTerminator`, `Deconvolution`,
`Stretch`, or a chain's steps joined with `+`), the target and channel, and
whether it is queued, with its place in line, or running, with its share
done. Its target and channel link to that target's **Stacks**. Because the
run waits in the builds' line, **↑** and **↓** move it and **×** takes it out
of the line. **Stop** ends a running RC-Astro run: the tool is killed, its
exchange folder is removed, the steps already finished stay cached, and the
button says `Processing was stopped`. A running stretch or deconvolution has
no **Stop**; it finishes in moments. A build you start still waits behind
processing runs asked for earlier unless you move it; automatic refreshes
stop for processing runs as they do for builds you start.

Processing runs survive a restart: the job journal keeps them with the
builds, in line order. A server stop kills a running RC-Astro tool at once
and removes its exchange folder; it does not wait minutes for the tool. The
steps of the chain that finished stay cached, so after the restart the run
resumes from the last of them and redoes only the step that was cut. A
stretch or deconvolution in hand finishes, which takes seconds; the run then
stops at its next check, before deconvolution or before each tool, and a
stretch that finished rendering keeps its result. A run still waiting leaves
the line and comes back in it. A page left open keeps polling through the
restart and shows the run again once the server is back. Because the tool
in hand is lost, a stop counts as a cut-off: a run cut off by two restarts
in a row is not started a third time, and the log says so.

### Re-apply processing when a stack refreshes

Processing applies to one revision of a stack. When a stack rebuilds,
PSF Guard can apply the previous stretch, deconvolution and RC-Astro settings
to the new revision. **Re-apply processing when a stack refreshes**, under
Settings → Processing → Stacking → Stack previews → Processing, is on by default.
Reprocessing runs even when no page is open.

- After a build you start, or an automatic build you take over, processing
  appears under **Started by you** and runs next, ahead of other queued
  builds. For an R, G and B rebuild, the order is R build, R processing,
  G build, G processing, then B build and processing. PSF Guard reserves the
  next queue position for up to one minute while it checks the tools.
  Once this processing starts, new work does not interrupt it. Stopping a
  processing run lets the next waiting run start. If you stop the build,
  completed channels wait for automatic reprocessing; stopping does not
  immediately start RC-Astro.
- After an automatic refresh, processing appears under **Automatic** as
  **Re-applying processing**. It waits for the project's refresh delay, and
  joins the queue once no work you started is running. In the queue it
  waits behind everything you started and behind builds of its own target,
  which may bring a newer stack. This avoids running RC-Astro after every
  frame in a burst. The job shows what it is waiting for. A build you start
  stops running automatic reprocessing, which waits for its turn again; an
  automatic refresh of the same project does the same. It resumes when its
  turn comes.
- PSF Guard processes only the newest stack for a channel. A newer stack
  cancels queued or running reprocessing for the old revision, including
  any running RC-Astro tool. Tool results from the old pixels are not reused.
- Until processing finishes, the card shows the previous processed result,
  marked `From the previous stack · reprocessing`, with the current status.
  The new result then replaces it and remains available after a reload.
- If processing fails, the card keeps the previous result and shows
  `reprocessing failed` with the reason. The log records the error, and
  PSF Guard does not automatically retry that revision.
- **Apply processing** or **Revert processing** on the new stack replaces
  scheduled reprocessing. Applying the same settings promotes the queued
  run to work started by you.
- Turning the setting off cancels reprocessing that has not started. A
  running job finishes, unless other work interrupts it; it then stays stopped.

Reprocessing survives a restart, including its priority as work started by
you or automatic work. PSF Guard restores queued and running jobs from the
job journal and schedules waiting jobs from the saved processing settings.
A run interrupted by two consecutive restarts, or one that cannot be
restored, stays stopped. The card shows the reason.

A channel's first stack has no earlier processing to re-apply. To process it
automatically, choose a [default View processing setup](#default-view-processing-setup).

## Follow color processing steps

Open a color card's **Processing stack**. **Setups** stays at the top; the
numbered steps below show the current choices. Expand a step to edit it.
Closing a step keeps your edits, and applying a saved setup fills the steps
without starting a build.

![Numbered color processing steps with saved setups above the flow](stack-color-flow-desktop.png)

- **Prepare inputs** chooses the channel-card tools and background correction.
  Expand **Per-channel tools** to inspect or override individual channels.
- **Subtract continuum** appears for combined recipes. It contains the linear
  fit, manual weights and advanced validation/export settings.
- **Process linear color** separates the color/nebula branch from the RGB-star
  branch. RGB BXT/NXT runs before Gaia and StarXTerminator. Natural RGB/LRGB
  emission amounts are here, after color calibration and before stretching.
- **Stretch and narrowband balance** contains physical narrowband stretches,
  balance, star masks and green reduction. RGB/LRGB cards show **Stretch
  channels** instead. Continuum-reference channels have no stretch lane here.
- **Combine and restore stars** contains broadband structure blending and RGB
  star reduction. Its summary shows the selected star policy and the resolved
  result when available. RGB reduction is disabled for explicit narrowband or
  no-star choices; its saved amount is retained.
- **Finish RGB** contains additional output stretch stages after composition.

Only the steps for the current recipe appear. The narrowband-only built-in
setup is offered on narrowband cards. Click **Apply processing stack** to
render the draft, or **Revert edits** to restore the applied settings.

The linear-color step shows the nebula and RGB-star branches separately. This
example uses edited BXT sharpening and halo values from a saved setup.

![Separate narrowband-nebula and RGB-star processing branches](stack-color-linear-branches.png)

On a phone, steps and controls wrap to the card's width:

<p>
  <img src="stack-color-flow-phone.png" alt="Color processing overview on a phone" width="350">
  <img src="stack-color-balance-phone.png" alt="Expanded narrowband balance and stretch controls on a phone" width="301">
</p>

## Named processing setups

Both processing editors can save their parameters under a name and load them
back later. **Setups** at the top of **View processing** and the color
**Processing stack** offers the built-in setups, the saved ones, **Apply
setup**, and **Save as…**. Applying a setup only fills the editor; nothing
renders until **Apply processing** runs it, so a setup is always inspectable
before it costs anything. The rest of the management — the full list across
both editors, deletion, import, and export — lives in **Settings → Presets → Processing setups**.

Setups are global. One list serves every configured database, stored in
`processing-setups.json` beside the database registry, so the desktop app and
a server keep them across restarts. On a server with accounts, viewers can
list, apply, and export setups; saving, deleting, and importing need an
editor.

A **view** setup holds a display stretch, optional deconvolution, and RC-Astro
tool steps with their parameters. A
**color** setup holds the whole pipeline: background extraction, per-channel
input processing, and output stretches. A color setup remembers the channels
it was saved from, and applying it to a card with different channels matches
channels by name: the rest fall back to the default input stretch, except that
one treatment shared by several saved channels follows the setup to every
channel. Deconvolution and RC-Astro steps never follow a setup onto a channel
it did not include; these remain opt-in per channel. A color setup also keeps
whether its inputs take these steps from each channel card; one saved before
that choice existed sets them itself. Saved tool settings remain visible and
removable when a server lacks that tool or its license.

The built-in setups are derived from the editors' own defaults and cannot be
deleted. In **Settings → Presets → Processing setups**, **Export all** downloads every saved setup
as one JSON file, and each row exports on its own; both use the same document
shape, so any export feeds the import. **Import…** merges such a file,
replacing setups of the same name, and refuses the whole file if any entry does not
validate. The server checks
every saved or imported setup against the same types the build endpoints
parse, so a setup that saves is a setup a build can use.

### Default View processing setup

A channel's first stack shows the automatic stretch until you process it. To
process every new stack the same way:

1. On a channel card, choose the settings under **View processing**, then
   **Save as…**.
2. Open **Settings → Presets → Processing setups**.
3. Click **Make default** on the setup's row. The row shows **Default for new
   stacks**.

When a channel is stacked for the first time, PSF Guard queues the setup after
the build. This includes builds you start and automatic builds. Until the run
ends, the card shows the automatic stretch and the setup's progress, such as
`Default setup “Usual” · queued`. If the setup fails, the card shows the reason
and keeps the automatic stretch. PSF Guard tries the setup again when that
stack rebuilds. To try sooner, apply the setup on the card yourself.

- Existing stacks do not change. When one rebuilds, it follows
  [Re-apply processing when a stack refreshes](#re-apply-processing-when-a-stack-refreshes).
- If you click **Revert processing**, PSF Guard does not apply the setup to
  that channel again.
- The setup runs even when **Re-apply processing when a stack refreshes** is
  off.
- If the stack rebuilds before the setup has finished, PSF Guard applies the
  setup to the newer stack. It uses the settings the setup had when the first stack
  was built.
- Color previews that take their steps from each channel card use the setup's
  deconvolution and RC-Astro steps.

No View setup is the default until you choose one. To stop using it, click
**Clear default** or delete the setup. A Color setup cannot replace it under
the same name. The default applies to every database on the server.

### Default color setup

New color previews start from the Color setup marked as the default. This
applies to the first color preview a build or an automatic refresh composes
for a target, to **Build** on a color card that has no preview yet, and to
**Reset defaults** in the color **Processing stack**. **Settings → Presets → Processing setups**
labels it **Default for new color previews**.

PSF Guard adds a Color setup named **Default** the first time it reads a
setups list that has no default. Its pipeline is the built-in one: background
extraction, an automatic MTF stretch on each channel, solar color calibration,
and inputs that take their deconvolution and RC-Astro steps from each channel
card. If you already saved a Color setup named Default, PSF Guard marks that
one instead. If a view setup is named Default, the new Color setup is named
**Default color**. PSF Guard writes the new setup to the setups file with your
next change to the list: `processing-setups.json` beside `config.json`, or
`<stem>.processing-setups.json` beside a custom database registry such as
`catalogs.json`. Until you save over it, its row shows **Not edited**.

- To change the default pipeline, apply the default setup on a color card,
  edit it, and choose **Save as…** with the same name.
- To use another pipeline, click **Make default** on that Color setup's row in
  **Settings → Presets → Processing setups**.

You cannot delete the default setup until another Color setup is the default.
You cannot save a view setup under its name either, with one exception: a view
setup named Default, saved or imported while the added Default is not edited,
takes the name, and the Color setup moves to **Default color** and stays the
default.

A default setup saved from some channels, such as an SHO card, gives the other
channels the stretch it applies to all of its own; when its channels have
different stretches, the other channels get the built-in stretch. A server
without a database registry uses the built-in pipeline. Changing the default
does not change color previews that already exist.

**Export all** leaves out the added Default until you edit it, since every
install has the same one. An import replaces the default setup when the file
has an edited setup of the same name, skips an unedited Default when this
install already has a setup of that name, and never changes which setup is
the default. The setups file records the default only when it is not
**Default**, so PSF Guard 0.12 and earlier can still read the file.

The whole **Stacks** panel collapses from its title, like the detail sections
inside it, and stays collapsed across reloads. **Card size**, at the top of
the view, sets how wide the stack and color cards are, from 300 to
1600&nbsp;px. Until you choose one, the cards fill the row: one to a row, or
two on a screen wider than about 2000&nbsp;px. A size you choose stays in this
browser and in the address; **Fit** goes back to filling the row. As many
cards fit to a row as the window allows, the rows sit centered, and a card
never grows past the window. Below 980&nbsp;px wide the cards take one
full-width column whatever the size. A
collapsed panel
shows how many remembered channels it is holding, or that a build is running;
the header's background jobs chip keeps reporting progress either way.

## Color previews from channel stacks

Once one target has completed mono stacks for **L/R/G/B** or **H-alpha/OIII**,
Stacks adds a **Combine channel stacks** section. Color generation is a
separate job: rebuilding or changing a color palette never changes the mono
integrations or their admission evidence.

Color follows the channels in the queue. Once a build leaves none of a
target's channels waiting, every color preview composed for that target
before is composed again from the newest stack of each of its channels, with
its kind, palette, crop and processing unchanged; one whose channels did not
change is left alone. A failed channel still releases the color its finished
siblings were waiting on; a stopped one does not, so **Stop all** starts no
color work, and the next build composes what is due. Each channel keeps its family: its
filter, exposure group, and whether WBPP or PSF Guard made it. A target with
no color preview yet gets its first one after a build started from Stacks,
for the whole set or one channel, or after an automatic refresh: LRGB when it
has L, R, G and B, else RGB, else the first narrowband palette its channels
allow, with the pipeline of the default Color setup (see
[Default color setup](#default-color-setup)). A narrowband palette is never
color calibrated, whatever the setup says. A role with two of PSF Guard's own
stacks, such as two exposure groups of R, is a choice left to you.

When you click **Build** or **Apply processing stack** on a color card, the
composition joins the queue at once, as **Preparing color preview**, and the
button reads **Preparing…**. If any of the target's channels is still queued,
building, or being prepared, the composition waits for those builds to finish
and the card shows **Waiting for the channel builds to finish**. It then uses
the newest stack of each channel: a channel stack you picked is replaced by
the newest stack of the same filter and exposure group. If a build leaves a
channel with no stack, the composition fails and the card explains which
channel is missing. You can stop a composition while it waits.

A color composition you start can run alongside queued or running stack builds
when either condition holds:

- PSF Guard has cached the prepared channels, including any deconvolution and
  RC-Astro results, with the same inputs and preparation settings.
- Every channel's deconvolution and RC-Astro results are already cached, or
  the composition needs none, and no other queued or running composition is
  preparing the same inputs. A channel card that ran the same settings on the
  same stack counts: the composition reads the card's results.

For example, change a color card's stretch, color calibration or crop and click
**Apply processing stack**. PSF Guard reuses compatible prepared channels.
The same rule applies to color previews after **Build current set** or **Build
channel**: once that target's channels finish, its color can compose while
other targets' stacks build.

Only one such composition runs at a time. Further compositions in this separate
queue run in request order. The header's jobs list shows **Composing color**
without a position in the build queue. While queued, the row shows **Waiting
for the composition ahead**. The composition and stack build share CPU and memory.

These compositions still use the build queue:

- Compositions that need deconvolution or RC-Astro results that are not cached.
- Compositions whose prepared inputs are not cached when another queued or
  running composition is preparing those same inputs.
- Automatic compositions after automatic stack refreshes. Starting one of
  these yourself while it is queued keeps its existing place.

After a server restart, PSF Guard applies the same rules to restored color
jobs. If a source channel rebuilds while a composition runs, that composition
keeps its saved result but does not replace the latest color preview.

- **RGB** requires one Red, Green, and Blue stack in its exposure band.
- **LRGB** requires one Luminance, Red, Green, and Blue stack in its exposure band.
  Luminance supplies the output luminance while Seiza retains the RGB
  chromaticity.
- **Narrowband** requires H-alpha and OIII. HOO and Foraxx HOO are then
  available. Adding SII enables SHO, SOH, HSO, HOS, OSH, OHS, and Foraxx SHO.
- The palette picker is part of the cache key. Previously generated palettes
  remain available, and selecting another palette builds or restores its own
  artifact.

### Automatic narrowband and RGB stars

Use the **✨ Stars** selector beside the palette to choose which stars the preview restores.

Use the regular narrowband card beside RGB and LRGB. Its header has three
choices: **Palette**, **Stars**, and **Edges**. You do not need to open a
custom combination to use automatic processing.

New narrowband previews start with **Palette → Automatic**. PSF Guard chooses
SHO when one usable SII stack matches the selected narrowband exposure band;
otherwise it chooses HOO. You can still choose a specific palette. An existing
preview keeps its saved palette and processing when you rebuild it.

**Stars** chooses what appears over the nebula:

| Choice | Result |
| --- | --- |
| Automatic | Uses RGB stars when R, G, B and licensed StarXTerminator are usable; otherwise keeps narrowband stars and explains the fallback. |
| RGB | Separates narrowband and RGB stars, then screens the RGB stars onto the starless narrowband nebula. A missing source or failed tool stops the build. |
| Narrowband | Keeps stars in the narrowband inputs. |
| None | Runs StarXTerminator and produces the starless narrowband nebula. |
| From channel cards | Preserves the behavior of an older saved preview, including its channel-card star removal. |

For the new star choices, the color build reuses channel-card sharpening and
denoising before alignment, but defers StarXTerminator to the **Stars** choice.
Star removal set on the color channels is also deferred. A failed explicit
RGB or None build leaves the previous completed preview available.

Open **Custom combination** within the card to choose exact source stacks.
**RGB star inputs** can use shorter exposures than the nebula. Automatic RGB
selection uses the same source origin as the nebula (PSF Guard stacks or WBPP
masters); an explicit selection can use another origin. Multiple RGB candidates
require a choice; Automatic keeps narrowband stars until the ambiguity is
resolved. All selected channels register onto the H-alpha grid. **Edges** also
respects RGB coverage when RGB stars are used.

Open **Processing stack → Stretch and narrowband balance** to adjust the
nebula. The initial narrowband recipe resolves one stretch from H-alpha and
applies it to the physical H-alpha, OIII and SII planes, then balances OIII and
SII toward H-alpha before the palette maps them to RGB. **OIII boost** and
**SII boost** start at 1; **Shadow protection** starts at 1 to protect each
channel's median background. Flat or noise-dominated channels stay unchanged;
the completed preview reports the reason. This is a display balance inspired
by Narrowband Normalization, with no claim of matching the PixInsight script.
A default Color setup with different per-filter stretches keeps those stretches.

RGB color calibration runs on star-containing linear RGB before star removal.
StarXTerminator always separates the RGB stars while the RGB image is linear.
New automatic recipes then apply **Star Stretch** only to the extracted linear
stars before screening them over the stretched nebula. Open **Processing stack
→ Combine and restore stars → RGB star stretch**. Lower **Amount** to make stars
fainter; 5 is the starting value, and 0 keeps the linear residual without a
nonlinear lift. The nebula stretch and BXT settings stay independent. **RGB star
reduction** can further reduce the stretched stars before restoration.

Saved setups keep **Auto MTF (legacy)** until you choose **Star Stretch** and
apply the processing stack. The legacy mode applies one linked display transfer
to the original and starless RGB pair before extracting the screen layer.
Star Stretch uses the tone formula published by [SetiAstro](https://www.setiastro.com/pjsr-scripts);
it does not reproduce PixInsight's optional saturation or SCNR processes.
The nebula's output stretch stages run after recombination. Foraxx keeps its
existing dynamic mapping and disables the new shared H-alpha stretch and
narrowband balance controls.

![Independent RGB star stretch controls](images/stack-rgb-star-stretch-desktop.png)

### Configure linear star separation

Open **Processing stack → Process linear color**. Each managed narrowband or
RGB branch has **Star separation** controls for StarXTerminator. **Tile Overlap**
starts at the installed tool's default and is saved with the processing setup.
The RGB branch also exposes its Gaia color-calibration choice, before SXT; saved
setups keep that choice separately from the false-color nebula.
The Stars selector controls which branches run; use Narrowband to keep native
stars, or None for a starless result. Star separation always runs on linear data.
The managed run keeps both the starless and stars images, with Unscreen Stars off.

Completed compositions retain each branch's exact cache ID, tool/model version,
resolved settings and links to its **Linear … starless FITS** and **Linear … stars
FITS**. Stretch, palette, green-reduction and star-reduction edits reuse those
linear outputs when their inputs are unchanged. Broadband structure blend
amounts also reuse them. Changing one branch's SXT settings reruns that branch;
new linear inputs, continuum coefficients, calibration or tool/model versions
invalidate the affected run. Default-valued SXT settings reuse the default run.

### Sharpen RGB stars with BlurXTerminator

Open the narrowband card's **Processing stack → Process linear color → RGB star processing**. Enable
**RC-Astro BlurXTerminator** and adjust **Sharpen Stars**, or add NoiseXTerminator. These
steps run on the linear RGB branch before Gaia calibration and
StarXTerminator. They apply when **Stars** uses RGB. The nebula keeps its own
channel and color processing. BXT starts off; enabling it uses the tool's
normal defaults, including stellar sharpening. The result reports the tools
that ran. A failed explicit RGB build keeps the previous completed preview.

### Combine broadband and narrowband images

Open a collapsed **RGB + emission**, **LRGB + emission**, or
**Narrowband + broadband structure** card below the ordinary previews. LRGB
appears when an L stack exists. Choose exact stacks under that card's
**Custom combination**; broadband and narrowband exposures may differ.
Ordinary RGB/LRGB and narrowband cards retain their current recipe.

Open **Processing stack → Subtract continuum**:

- **Automatic** fits each line on aligned linear inputs. Choose how under
  **Method**; see
  [Choose how the continuum is fitted](#choose-how-the-continuum-is-fitted).
  Producer clipping maps exclude saturated stars. If those maps are missing,
  enter known saturation limits for the exact prepared pixel units under
  **Advanced fit and saturation limits**, or choose Manual/Off. The server
  never guesses a ceiling from the image maximum.
- **Manual** requires each reference weight. For OIII, leave **Stellar B/G
  flux ratio** blank to use a measured ratio, or enter one if photometry
  cannot measure it. Manual results are labeled as manual.
- **Off** preserves the original narrowband signal, including continuum.
  In RGB/LRGB + emission it adds no emission contribution.

#### Choose how the continuum is fitted

With **Automatic**, **Method** has the three choices PSF Studio has:

- **Stars**, for nebulae and star fields. It fits a weight for each of two
  stacks, so red and blue stars are both cleared: R and G under Ha and SII,
  G and B under OIII. A weight may be negative.
- **Galaxy**, for galaxies. It fits the galaxy's red, middle and blue thirds
  to their own colors, and the field stars around it. Turn on background
  extraction first if the stacks have gradients.
- **One scale** gives each line one scale, whatever the color of the stars:
  R under Ha and SII, and G and B under OIII. New previews start with it,
  and saved previews and setups keep it until you change **Method**.

**Strength %** changes how much is subtracted. **Galaxy** also has **Core
strength %** and **Color cutoff**. See
[Subtract continuum from a line](../studio/README.md#subtract-continuum-from-a-line)
for when to change them.

**Stars** and **Galaxy** judge the fit by the light left in the stars. They
do not use the pixel profile check, which can refuse **One scale** when the
narrowband and broadband stars differ in shape. Look at **Residual preview**
for rings around bright stars. **Galaxy** can still run without clipping maps
or saturation limits, and then uses the scale of the galaxy's edge around it.

**Match continuum PSFs** works with **One scale** only. **Calibrated line-flux
export** works with **One scale** or **Manual**.

#### Set the amounts and check the result

Each natural-color line starts with **Emission amount** 0.25. **Add positive
emission only** starts on and affects only the display contribution; signed
residual downloads retain negative pixels. Broadband star colors are calibrated
before emission addition, with those gains applied to the contribution. L
joins through the existing luminance step, then the result is stretched.
A failed line is omitted and the broadband preview completes with warnings.

A mapped palette starts with **Broadband structure** 0, using the mapped nebula.
Increase it toward 1 to mix the prepared starless broadband structure. Choose
RGB/Automatic stars to restore one RGB star layer, or None for a starless
result. **RGB branch processing** applies BXT/NXT to the RGB branch used for
broadband structure as well as its optional stars. SXT is required for both
branches. A required line that fails Automatic stops that build and keeps the
previous preview; inspect its fit, choose another **Method**, Manual or Off, or
choose another palette. Continuum subtraction always precedes SXT on the exact
linear inputs. No fitted plan is transferred onto changed starless
pixels.

Expand **Continuum results** to inspect weights, used and held-out star counts,
RMS, the stellar residual plot, and the full report. Open **Residual preview**
or download **Signed residual FITS**. The residual is not calibrated pure line
flux: broadband filters can also transmit nebular lines, and aperture-level
PSF compatibility does not guarantee perfect cancellation of every star.
Fits examine eligibility before the 400 usable-star budget and validate the
sample against the broader eligible pool. **One scale** also requires held-out
pixel-profile validation: the 90th percentile noise-adjusted absolute residual
must be at most 15% of stellar flux. The report shows separate core/halo
fractions. This catches rings that an aperture-sum check can miss.

With **One scale**, under **Advanced fit and saturation limits**, enable
**Match continuum PSFs with Gaussian broadening** to prepare copies for fitting and subtraction.
Leave **Target FWHM (pixels)** blank to choose 1.05 times the broadest measured
profile, or enter a target at least as broad as every input.
Default 8/12/20 photometry permits targets up to **8 pixels**. Larger targets
require larger aperture/sky-annulus radii in the options JSON, with a hard
target limit of 32 pixels. The result shows the target and kernel widths. Original RGB stars keep their
own processing. Gaussian matching may leave different halo shapes; pixel
validation still decides acceptance. Disable matching before choosing Manual.

Under **Stretch and narrowband balance**, optionally enter an exclusion radius
for stars in the balance statistics. Blank includes stars. **Reduce green
excess** starts at 0; it changes mapped display nebula before broadband
structure and RGB stars are restored. A value of 1 removes green above both
red and blue, preserving neutral pixels.

**Calibrated line-flux export** accepts a response calibration JSON for exact
source objects from the full fit reports. Supply calibrated NB/reference
responses, explicit calibrated residual zero levels, line labels, a revision
and common flux unit. PSF Guard corrects
broadband line leakage and exports signed **Calibrated line flux FITS** plus a
**Response and uncertainty report**. Without calibration, downloads remain
emission residuals. Unknown covariance is reported as unknown uncertainty;
response and coefficient uncertainty are not included. Display amounts continue
to use the signed residuals. Invalid calibration stops the build.

Adjusting an emission amount reuses the exact fit and residual; changing sources,
fit controls or matching rebuilds them. Color BXT/NXT on RGB/LRGB + emission
processes the broadband base before Gaia calibration and emission addition.
Channel SXT is unsupported for this natural-color recipe: choose **Set in this
build** and remove SXT, or select a mapped recipe with RGB stars.

See the [combined-image processing contract](design/color-channel-processing.md#subtract-continuum-for-combined-images)
for cache boundaries, units and recovery behavior.

With exposure grouping enabled, the default cards match channels by their
recorded duration ranges, not their filter-specific group identifiers. Starting
with the shortest range, a band accepts another channel only while its longest
exposure remains less than twice its shortest. The whole range must fit, so
small timing differences can match without chaining short and long exposures
together. RGB and LRGB use their required channels. Narrowband bands include
the available H-alpha, OIII, and SII stacks so palette changes stay within the
same exposure band; each palette still requires only its own channels.

Incomplete bands show their missing roles and cannot build. Multiple candidates
for the same role remain ambiguous rather than choosing one arbitrarily.
Unknown durations and ranges already spanning a factor of two or more require
manual selection. Open **Custom combination** for the target and composition
to choose those inputs, deliberately mix short and long exposures, or inspect
a saved custom combination. A source that disappears or changes revision must
be chosen again; PSF Guard never silently substitutes another stack.

PSF Guard recognizes the ordinary short and long filter names (`L`, `Red`,
`Ha`, `H-alpha`, `OIII`, `SII`, `O3`, and `S2`) plus descriptive names such as
`Red`, `H-alpha`, and `OIII` as distinct tokens in vendor labels. It
deliberately does not guess when two stacks in a band map to the same role or
when a multi-band filter name is ambiguous. Choose a known-role stack under
**Custom combination**, or rename ambiguous Target Scheduler filters to make
their roles explicit before building color.

PSF Guard prepares the channels of a color preview in this order:

1. Load each channel's stack.
2. Measure how each channel registers onto the reference stack: R for RGB, L
   for LRGB, or H-alpha for narrowband. The measurement uses the stacks as
   they came, so no tool setting changes it. The channels can have
   [different binning](#combine-channels-of-different-binning).
3. Run each channel's deconvolution and RC-Astro steps on its own stack, the
   same way and in the same cache as its channel card.
4. Fit and correct each channel's background.
5. Resample each channel onto the reference with the transform from step 2.
6. Normalize each channel, apply its stretches, and compose.

### Combine channels of different binning

You can combine channels captured with the same telescope at different
binning, such as 1×1 H-alpha and SII with 2×2 OIII, or 1×1 L with 2×2 RGB.
Build the color preview as usual. PSF Guard matches the stars with the finer
channel binned 2, 3 or 4 times, then resamples the other channels onto the
reference stack. The same applies to a channel stacked with 2× drizzle beside
one without it.

The color preview has the reference stack's pixel size: R for RGB, L for LRGB,
or H-alpha for narrowband. If that channel is the binned one, the other
channels are binned to match it. For a full-size picture, capture the
reference channel at 1×1, or rebuild its stack with 2× drizzle.

### Correct the background

PSF Guard uses `seiza-background` to fit and correct each
linear channel independently. Background extraction is enabled for new UI
builds and defaults to additive subtraction, which removes the fitted gradient
while preserving that channel's robust sky reference level. Multiplicative
division is available for vignetting-like fields, and extraction can be
disabled when the source stacks are already corrected. A strength control can
apply part of the fitted correction when a full pass is too strong.

The default automatic model compares constant, linear, and quadratic surfaces
on held-out samples, then picks the simplest model that earns a clear
improvement. It does not consider a radial-basis surface by default. That model
can follow smaller-scale variation, but costs more to apply and can mistake
real extended emission for sky. Enable it only as an advanced option, or select
a fixed polynomial or radial-basis model for manual control.

For a gradient that a plane or a gentle curve cannot follow, such as a glow
from one corner of the frame, choose **Multiscale** under **Surface model**.
It models the background from the whole frame down to **Scale**, and leaves
stars and objects smaller than about half of **Scale** out of the model.

| Setting | Range | Default | What it changes |
|---|---|---|---|
| Scale (fraction of frame) | 0.0157 to 0.5 (1/64 to 1/2 of the stack's longer side) | 0.125 | The smallest structure the model follows. A smaller value follows more local gradients and removes more of an extended object. |
| Smoothness | 0 to 1 | 0.5 | How much each scale is evened across its neighbors. |
| Object protection | 0 to 1 | 1 | How far a region the size of Scale is held to its surroundings, so the model passes under an object that size. Lower it if a real gradient that size is left in. |

The sample settings (Samples per axis, Sample radius, Search steps, Noise
sigma, Fit sigma and Rejection passes) do not apply to Multiscale, and the
controls hide them. Border fraction, the correction mode, the strength and
catalog protection apply as they do to the other models. If the target is
larger than about half of Scale, raise Scale: the model cannot tell a large
faint object from a gradient of the same size. On three 6248 by 4176 stacks
of M 27 (red, green, blue) the medians of sky patches across the frame
spread over 5.3, 8.4 and 11.0 ADU before correction, 1.8, 4.4 and 5.0 ADU
with the automatic surface, and 1.1, 1.7 and 1.8 ADU with Multiscale at its
defaults; the nebula's flux, measured in an aperture against a ring around
it, changed by under 2 % with either.

Automatic selection scores every channel, but all channels of one color
preview get the same surface. PSF Guard averages each candidate's held-out
error across the channels, picks one model by the same rule, and refits any
channel whose own choice differed. Correcting one channel with a curve and
another with a constant tints the corners; on an NGC 7023 RGB stack that
mismatch left the preview green in one corner and magenta in the opposite
one. The manifest keeps each channel's candidate scores beside the shared
choice.

When a channel stack has a fresh pixel-derived plate solve, PSF Guard protects
large cataloged emission regions from background sampling. It uses closed
catalog or curated contours when the object catalog supplies them, then falls
back to the object's projected ellipse. Embedded FITS WCS alone does not enable
this protection. Each channel uses its own stack reference frame, and PSF Guard
maps its catalog bounds through the stack's saved source-to-output transform
before it fits the background. The manifest records the reference image,
catalog version, object names, region count, and a geometry fingerprint. These
values form part of the cache key and stale check, so a new solve or catalog
projection cannot reuse or present a fit made with stale bounds. After
correction, each non-reference stack is resampled onto the reference with
the transform measured by the same bounded Seiza star/similarity
registration used by the Seiza color CLI.

The **Processing stack** editor exposes correction mode and strength, automatic
or fixed surface selection, sample-grid density and radius, sample-search
steps, sample and fit rejection thresholds, rejection passes, border exclusion,
and model-specific controls. After alignment PSF Guard robustly normalizes
each input and applies that role's ordered stretch stages before
composition. Which deconvolution and RC-Astro steps each input runs is set
under **Deconvolution and RC-Astro**, described below. Expand those input lanes
or RGB output to add, edit, remove, and reorder Seiza
identity, linear, asinh, percentile-asinh, MTF, GHS, Auto-MTF, median anchor,
layered and Layered, HDR stages.
**Apply processing stack** starts a new cached color job; **Revert edits**
returns to the last rendered pipeline and **Reset defaults** restores additive
background extraction, deconvolution and RC-Astro steps from each channel card,
color calibration on for RGB and LRGB, one Auto-MTF stage per input, and no
post-composition stage.

Each color input offers the same BlurXTerminator, NoiseXTerminator, and
StarXTerminator controls as mono view processing. Tools run before that
channel's stretches, not on the already-stretched RGB composition. The job
retains each tool's CLI/model version and the requested parameters. Processed
input FITS downloads remain available; star removal preserves a separate
stars FITS as well as the starless channel used for composition. Named color
setups include these tool steps.

A channel's tools run on that channel's own stack, before background
extraction and alignment, and use the same cache as its channel card. The
results depend only on the stack and the tool settings:

- When a card and a color preview use the same settings on the same stack,
  the tools run once. Whichever runs first stores the result, and the other
  reads it. This holds whether the input follows its card or sets its own
  steps.
- New frames in OIII rerun the tools on OIII alone; H-alpha and SII reuse
  theirs. A new reference stack reruns no other channel's tools.
- Changing background extraction or a stretch reruns no tools.

The background fit, alignment and normalization still run again whenever an
input changes, but they take seconds where a tool can take minutes.

### Deconvolution and RC-Astro on color inputs

**Deconvolution and RC-Astro** in the **Processing stack** editor chooses where
each input's deconvolution and RC-Astro steps come from:

- **From each channel card** is the default for a new color preview and for
  **Reset defaults**. Each input runs what its channel's card applied to the
  stack the preview uses: a card showing BlurXTerminator gives that input
  BlurXTerminator, and a card showing only a stretch gives it no tools. The
  server reads the cards when the
  preview is built, so an automatic rebuild after new frames follows the cards
  too. When **Re-apply processing when a stack refreshes** is off, a refreshed
  stack's card shows no processing, so the automatic rebuild runs no
  deconvolution or RC-Astro on that channel. Apply the steps on the card again,
  then build the color preview. A card that applies other steps afterward
  makes the preview out of date; build it again to use them. Each input lane
  shows what its card had applied when the preview was built and, when the
  card has changed since, what it applies now.
- **Set in this build** shows the deconvolution and RC-Astro controls in each
  input lane. Choosing it starts from what the cards show, so nothing you tuned
  on the cards is lost.

Color previews made before this choice existed keep their own settings. When
an input's settings match its card's, the color preview uses the card's
results and runs no tool again.

Color previews built before tools ran on each channel's own stack ran them
after registration. Such a preview shows as out of date, and the next build
runs its tools in the new order once. Previews without deconvolution or
RC-Astro keep their cached results.

![RC-Astro tools configured on a linear red input before its display stretch](stack-rc-astro-color-desktop.png)

### Processing on the color channels together

**Processing on the color channels together** in the **Processing stack** editor runs
BlurXTerminator and NoiseXTerminator on the aligned, normalized channels as
one three-channel image, after alignment and before color calibration and the
stretches. It is off by default and is shown when the server has RC-Astro.

- BlurXTerminator starts in **Correct only** mode, which corrects star shapes
  and the color fringes left where the channels' stars differ, without
  sharpening. Sharpen each channel on its card or in its input lane instead.
- NoiseXTerminator reduces color noise, which a run on one channel cannot see.
- StarXTerminator is not offered here; it runs on channel stacks.

The image is the channels the composition colors with: R, G and B for RGB and
LRGB, whose luminance is left out, and H-alpha, OIII and SII for a narrowband
palette. A palette without SII sends OIII twice and keeps one copy. Each step's
result is cached under the prepared channels and the tool settings, so a
change to calibration, a stretch or the crop reuses it. **Processed color
channels FITS** downloads the result as a three-channel FITS.

**Correct only** in any BlurXTerminator section sets Sharpen Stars, Sharpen
Nonstellar, Adjust Star Halos and Nonstellar PSF Diameter to 0, with
automatic nonstellar PSF on and lunar/planetary mode off. These are the values
rc-astro's own `--correct-only` switch uses, and they give the same pixels.

Every intermediate remains `f32`, and each automatic stage resolves against
the preceding stage's output. These are sequential transfer passes, not pixel
values added together. Seiza receives the independently prepared channels as
display-referred inputs, so Foraxx uses those values directly instead of
applying a second shared stretch. RGB output stages may use linked, unlinked,
or luminance-preserving color strategies. The downloadable RGB FITS contains
the exact processed color result, records `COLORSPC`, `SEIZACLR`, and
`SEIZATRF='DISPLAY'`, and preserves supported WCS cards from the reference
stack. The manifest retains the requested background configuration,
per-channel deconvolution parameters and peak/flux diagnostics, and stage
arrays, plus each resolved background model and Seiza stretch plan. The UI
reports the chosen surface, accepted/candidate sample counts, resolved sample
radius, protected-region count, and protected object names for every input
role. The complete processing definition, resolved dependency versions, source
revisions, and solver-derived protection are part of the job ID, so
applying the same pipeline restores its prior artifact. Artifacts from before
background extraction are rebuilt with the new additive default; a current
artifact whose extraction was explicitly disabled keeps that choice.

PSF Guard caches each set of prepared linear inputs after optional
deconvolution and RC-Astro, background correction, alignment, and
normalization. Input or
output stretch edits reuse those FITS files, so they do not repeat source
loading, tools, background fits, or registration. Aligned channels may
contain `NaN` at uncovered borders. The tools run before alignment, so they
never see the borders alignment adds; normalization and the stretches keep the mask
instead of treating gaps as data.

### Color calibration

RGB and LRGB previews, and one-shot-color stacks, are color calibrated
against Gaia star colors by default. Narrowband palettes are false color and
never are.

Seiza does the calibration (`seiza_compose::calibrate_and_stretch`). It
measures each Gaia star in R, G and B, fits instrumental color against Gaia
BP−RP, and finds the gains that make a star the Sun's color come out white.
It also offsets each channel so the sky is one gray. PSF Guard gives Seiza
the solution of the image it calibrates: the fresh pixel solve of the
reference stack's reference frame, carried through the stack's saved
source-to-output transform and, for a composition, its edge crop
(`seiza_compose::transform_wcs`). Every other channel was registered to
that stack's grid (R for RGB, L for LRGB), so the stars land on all three
channels.

#### Filter and sensor curves

Under **Color calibration**, **LRGB filters** chooses how Seiza predicts
each star's colors:

- **None** (the default) fits the stars' instrumental
  colors against Gaia BP−RP, as above. It needs no curves, but a field whose
  stars are all of similar color gives it little to fit.
- A filter set predicts each star's colors through the filters' curves and
  the sensor's quantum efficiency, so the stars only fix each channel's
  overall scale. The sets are **Chroma LRGB**, **Antlia LRGB-V Pro**,
  **Astronomik Deep-Sky RGB**, **Baader LRGB CMOS** and **Chroma Sloan**,
  which takes i′ as red, r′ as green and g′ as blue.
- **Sensor** is **From camera** by default: PSF Guard reads the
  camera from the reference frame's FITS header (`INSTRUME`) and knows the
  monochrome ZWO, QHY, Player One, ToupTek, Altair and Atik cameras with a
  Sony IMX571, IMX455, IMX585 or IMX533. Choose the sensor, such as
  **IMX571 mono** for an ASI2600MM, when the card says it is not known; until
  then the stars' colors are fitted without curves. Each sensor's tooltip
  names its cameras.
- A one-shot-color stack has no **LRGB filters** choice. Its **Sensor** lists the
  color sensors: the Sony IMX571, IMX455, IMX585, IMX533 and IMX294 of the
  ZWO, QHY, Player One and ToupTek color cameras, found from the camera's
  name by default. The sensor's own red, green and blue pixels are the
  curves, behind a UV/IR-cut filter that passes 400 to 690 nm, as a
  one-shot-color camera images through. A color camera PSF Guard does not
  know is fitted without curves.

Chroma publishes measured curves, for its 3, 5, and 8 nm narrowband filters
too. Antlia, Astronomik, and Baader publish charts, which Seiza digitized;
their narrowband filters are modeled from the stated center and width. Sony
publishes its sensor curves only as graphs. Checked against Siril's SPCC
database, the Antlia, IMX585, and IMX571 curves agree within about 1% in the
resulting gains. Astronomik's and Baader's current charts differ from the older
curves in Siril by 4 to 6 nm at some edges, which shifts gains by 7 to 12%;
the charts match the makers' stated passbands. The color sensors' curves are digitized from
Player One's charts; the IMX571, IMX455, IMX533 and IMX294 curves predict
star colors within 6 mmag of Siril's scans. Player One's current IMX585
chart differs from the older one Siril scanned by up to 27 mmag.

#### Color space

A calibration through a filter set's or a color sensor's curves also
converts red, green and blue from the camera's colors into the color space
the picture is shown in. Seiza fits a matrix that makes the camera's
channels, through their curves, match the standard observer's as closely
as three channels can, keeping white white. It applies the matrix after
the gains. A color outside the space loses saturation but keeps its
brightness and hue.

- PSF Guard's previews convert into sRGB, the space a browser shows their
  images in. A color preview carries the sRGB profile to say so.
- PSF Studio converts into Rec. 2020, the space it composes pictures in,
  and its red, green and blue layers are colored with Rec. 2020's
  primaries. A color keeps its full saturation until the canvas or an
  export maps it to a display's or a file's space. When a step changed
  some of red, green and blue but not all three, Studio cannot mix them:
  the channels stay in the camera's colors, and the preparation report
  says why.
- A calibration without curves fits only the gains and leaves the camera's
  colors as they are. PSF Guard's calibration line under a color preview,
  Studio's problems list and the preparation report then say "Colors kept
  as the camera recorded them" with the reason: no **LRGB filters** are
  chosen, or the camera's sensor is not known. Under **LRGB filters**,
  **None** also shows this as a hint before the preview is made. Choose the
  filters, and the sensor when **From camera** does not find it, to convert
  the colors. Narrowband lines are false color and are never converted.

Filters with flat tops and sharp edges see color differently from the eye,
so no matrix matches it everywhere. Stars, whose spectra are smooth, come
out close: through Chroma's RGB filters and an IMX571, a black body's color
is within 0.013 in chromaticity at 3,000 K and 0.001 at 6,500 K. A
one-shot-color preview calibrated through its sensor's curves before PSF
Guard converted colors shows as out of date. A color preview made with a
filter set before then is not reused: PSF Guard composes it again.

#### Star spectra

A star is modeled as the black body whose BP−RP through Gaia's own
passbands matches the star's: it has the star's measured slope across the
filters. On a field of 530 stars through Chroma RGB and an IMX571, this
cuts the scatter of the stars about the fit by more than a third (red 0.039
to 0.024 magnitudes, blue 0.034 to 0.022), compared with the black body at
a main sequence star's temperature, which earlier releases used.

Gaia also measured a low resolution spectrum (an XP spectrum) of 220 million
stars. When Seiza's Gaia spectra catalog, `stars-gaia-spectra.bin`, is
installed beside its other catalogs, a star with a spectrum there is
predicted from its own spectrum, absorption bands included. The catalog
holds the 6.9 million stars to G 13, 716 MB, sampled every 10 nm from
400 to 800 nm; beyond that each star continues as its black body.

To install it, open Settings → Storage & backups → Reference catalogs and
click **Install** beside **Gaia spectra**, below Gaia colors. In PSF
Studio, open Settings, Catalogs and models, and click **Install** in the
**Gaia spectra** row. Both download Seiza's published copy, about 720 MB,
into the catalogs folder; PSF Studio can also read the copy of a PSF Guard
server on the same computer or download it from a server. On the command line, `seiza setup --gaia-spectra`
installs it too. PSF Guard reads the catalog from its catalogs folder, the
one its settings give, as it reads Gaia colors.

To build the catalog yourself from GAVO's copy of Gaia DR3 (about 4 GB,
resumable, about three hours):

```bash
seiza download-data gaia-spectra --output raw/gaia-xp
seiza build-data gaia-spectra --input raw/gaia-xp --output stars-gaia-spectra.bin
```

Every calibration through curves then uses the catalog, in PSF Guard's
previews and in PSF Studio. Installing or replacing it marks previews calibrated
before as out of date. The card's calibration line says how many stars
their spectra predicted, as `120 stars from their Gaia spectra`. Gaia's
data are © ESA/Gaia/DPAC, under CC BY-SA 3.0 IGO.

See Seiza's
[spectral model](https://github.com/theatrus/seiza/blob/main/docs/design/color-calibration.md#spectral-model).

### Calibrate against Gaia DR4

Gaia DR4 data in the catalogs folder gives color calibration fainter
stars to measure. Gaia colors holds calibration stars to G 13. A picture
with a narrow field often has only a few dozen of them. A DR4 sky cell
holds calibration stars to G 17, which is usually several hundred on the
same picture.

PSF Guard and PSF Studio read these Gaia DR4 files when they are in the
catalogs folder, beside Gaia colors:

| File | What it holds | Size |
|---|---|---|
| `gaia-dr4-g20-science-pixel-NNNNNNNN.bin` | One sky cell to G 20. Seiza divides the sky into 768 cells, each about 7° across. | 6 MB to 580 MB |
| `gaia-dr4.bin` | The whole sky, to G 13 in the smaller Gaia DR4 set and to G 17 in the bigger set | 775 MB or 11.6 GB |
| `gaia-dr4-xp-pixel-NNNNNNNN.bin` | The XP spectra of one sky cell's stars, for calibration through filter and sensor curves | up to 34 MB |

`gaia-dr4.bin` comes with a set of Gaia DR4 catalogs. In PSF Guard,
choose **Gaia DR4, smaller set** or **Gaia DR4, bigger set** under
**Catalog package** in **Settings → Storage & backups → Reference
catalogs**. In PSF Studio, use the **Gaia DR4 catalogs** row in Settings.
The smaller set's calibration stars reach G 10, fewer than Gaia colors
gives, so keep Gaia colors installed beside it.

#### Install the sky cell a picture lies in

PSF Guard and PSF Studio offer the sky cell of a picture that was not
measured against Gaia DR4. The picture needs a plate solve and must lie
inside one sky cell. Nothing is read from Seiza until you click.

On a PSF Guard preview card, the calibration line has the button for an
editor:

1. Click **Check Gaia DR4**. The server reads which files Seiza publishes
   for the picture's sky cell.
2. Click **Download Gaia DR4 (size)**. The button shows the size of the
   download. The server installs the sky cell's catalog, and its XP
   spectra when Seiza publishes them, in its catalogs folder. The job line
   lists the installation and can stop it.
3. When the line shows that Gaia DR4 is installed, build the preview again.
   The calibration line then shows `Gaia DR4 stars`.

In PSF Studio, the Color calibration step has the same two buttons under
its calibration note. Studio installs the files in its own catalog folder
and then prepares the picture again, so the picture is calibrated against
Gaia DR4 without another click. Studio does not show the buttons while it
reads a PSF Guard server's catalog folder in place; install the sky cell
from that server's preview card.

When Seiza has not published the sky cell yet, the line or the step says
so. A picture that crosses the edge of a sky cell gets no download,
because no single sky cell covers it. The same applies to a dated picture
that lies within the margin described in
[Stars are measured where they were when the picture was taken](#stars-are-measured-where-they-were-when-the-picture-was-taken).

#### Install a file yourself

To download any of the files, use Seiza's command line with the file's
name and your catalogs folder:

```bash
seiza download-data prebuilt --gaia-release dr4-g17 --file gaia-dr4-g20-science-pixel-00000211.bin --output /path/to/catalogs
```

Seiza's [DR4 manifest](https://downloads.seiza.fyi/data/v6/manifest.json)
lists the files it publishes. Seiza is still publishing sky cells and XP
spectra, so a cell or its spectra may not be there yet.

#### Which catalog a picture uses

For each picture, calibration uses the installed catalog with the faintest
calibration stars that covers the whole picture:

1. a sky cell, when the picture lies inside the cell;
2. `gaia-dr4.bin`;
3. Gaia colors.

A picture that crosses the edge of a sky cell is not covered by that cell,
so calibration uses `gaia-dr4.bin` or Gaia colors for it. Keep Gaia colors
installed: it covers every picture.

#### Stars are measured where they were when the picture was taken

A Gaia DR4 file records each star's position in mid-2017 and how fast the
star moves across the sky. When the plate solve records the date of the
picture, calibration moves each DR4 star to where it was on that date, so
a fast-moving star is still measured at its own pixels. The date comes
from the reference frame's `DATE-OBS` header, or from the `DATE-AVG` or
`DATE-OBS` header of a stack file that PSF Studio solved. Without a date,
calibration uses the positions of mid-2017. Gaia colors records no
motions, so its stars are measured where that catalog places them.

To find the moved stars, calibration reads a margin around a dated
picture: 12″ for each year between mid-2017 and the picture's date. A sky
cell covers a dated picture only when the picture and that margin lie
inside the cell. For a picture taken in 2026, the margin is about 100″.
The buttons that offer a sky cell use the same date, so they offer a cell
only when calibration would use it.

In a calibration through filter and sensor curves against a DR4 catalog, a
star is predicted from its XP spectrum in an installed
`gaia-dr4-xp-pixel` file. A star with no spectrum there is predicted from
the Gaia spectra catalog when it is installed and holds the star, and
otherwise from its BP−RP color.

The calibration line shows when a DR4 catalog was used, as
`Calibrated on 310 Gaia DR4 stars`. Adding, replacing or removing a DR4
file marks previews calibrated before as out of date.

#### Star removal before calibration

Calibration measures stars, so a channel whose stars a StarXTerminator step
removed cannot be measured. When a channel's RC-Astro steps remove the stars
of R, G or B, PSF Guard measures the gains on the stacks as loaded, with
their stars, put on the reference's grid, and applies them to the starless
channels. The sky is then made one gray on the starless channels. The card's
calibration line says `measured before star removal`. PSF Studio does the
same: its Color calibration step measures the stacks as registered, wherever
the step sits among the picture's steps.

#### Narrowband lines

In PSF Studio, select the Color calibration step from an H-alpha, OIII or
SII input to calibrate the lines: it shows **Narrowband filters** there,
in place of the LRGB filters the step shows from L, R, G or B. Choose the
filters the lines were taken through: **Chroma 3 nm**, **Chroma 5 nm**,
**Chroma 8 nm**, **Antlia 3 nm Pro**, **Antlia 4.5 nm Edge**,
**Astronomik MaxFR 6 nm**, **Astronomik MaxFR 12 nm**, **Baader
Ultra-Narrowband 3.5 nm** (its OIII is 4 nm) or **Baader CMOS 6.5 nm**. They
may be another maker's than the LRGB filters. **None**, the default, leaves
the lines as they are. A picture that turned on the earlier **Narrowband**
switch keeps calibrating its lines through its LRGB filters' maker's set. The stars' continuum through each 3 nm filter sets the
gains that make emission lines of equal flux come out equal, with H-alpha's
gain 1, so the ratios of the lines are physical rather than the filters'
widths and the sensor's efficiency at each line. A palette still maps the
lines to colors as it likes. Few stars are bright enough through 3 nm
filters, so a field needs many bright stars; when there are too few, the
step says so and leaves the lines as they are. A picture without SII
calibrates OIII against H-alpha alone. PSF Guard's narrowband color
previews are not calibrated.

Where calibration runs depends on the stretches:

- **The composed channels share their stretch stages**, as they do by
  default. The channels are composed linear. For RGB, Seiza then calibrates
  the composition and stretches it with those stages and the RGB output
  stages, so one linked stretch keeps the calibrated balance. For LRGB, the
  R, G and B channels are calibrated before luminance joins them, and the
  composition is stretched the same way.
- **The channels have stretches of their own.** R, G and B are calibrated
  before anything stretches them. Each channel then gets its own stretch, as
  configured, which pulls it toward its own median and undoes most of the
  calibration. The card adds `channels stretched separately` to its
  calibration line. Give the channels the same stretch to keep the balance.

Bright star cores clip in the raw frames, at a different level in each
channel once the stack scales them, so calibration's gains would tint them
cyan or blue. Each stack therefore keeps where its frames clipped, in
`group-N-clipped.fits` beside its FITS. After calibrating, Seiza gives each
of those pixels the color of the unclipped light around it: it looks
outward in eight directions for the first pixel that did not clip, up to 48
pixels away, and the clipped pixel takes the mean of those colors at its own
brightest channel's level. A star's clipped core takes the color of the
star's halo. A clipped pixel with nothing unclipped in reach is rendered
neutral. The change is none where under 5% of a pixel's frames clipped and
full at half. A composition takes, at each pixel, the largest share any
color channel clipped, carried through that channel's registration;
luminance does not count. A stack built before PSF Guard kept the map, a
WBPP stack, or a sensor whose saturation level is unknown has no map, and
its cores calibrate as before. A starless image, from StarXTerminator in the
stack's or a channel's RC-Astro steps, is left as it is: its clipped cores
became nebula. A composition whose channels share their stretch has its
clipped cores colored even when calibration cannot run, since Seiza does so
before it stretches; elsewhere only a calibrated image has.

Before 0.15 those pixels were rendered neutral, so every star bright enough
to clip was white in the middle.

PSF Guard hands the shared stages to Seiza as per-channel stretches. Once
Seiza has calibrated, it links them, so the balance survives. When
calibration cannot run, Seiza keeps them per channel, so the preview looks as
it would without calibration. One linked stretch of uncalibrated channels
would show the camera's color cast.

The card shows what happened, as `Calibrated on 143 stars · R ×1.12, B ×0.87`,
or why it did not:

- **Gaia colors not installed.** Install **Gaia colors** (about 480 MB) in
  Settings → Storage & backups → Reference catalogs. The card's **Install**
  opens Settings there.
- **Reference frame not plate solved.** For a single-field stack, solve that
  frame. Embedded FITS WCS does not count.
- **Mosaic not plate solved.** PSF Guard solves the integrated mosaic when
  color calibration runs. It caches that pixel solve with the mosaic and
  retries after missing solver resources become available. The tooltip shows
  the solver's failure reason when a solve could not be obtained.
- **Too few Gaia stars.** The catalog stops at G 15. Seiza needs 20 clean,
  uncrowded stars down to G 13 for each fit, which a narrow field can lack.
- Anything else shows Seiza's reason.

Turn calibration off with the **Color calibration** switch in the
**Processing stack** editor.

Mosaics have no single reference-frame ID. Their RGB, LRGB, RGB-star and OSC
calibration uses a pixel solve of the integrated canvas, carried through any
composition crop. PSF Guard does not reuse a panel's WCS after mosaic
undistortion. Older uncalibrated previews are marked out of date; choose
**Build current set** to refresh them from the cached channel stacks.

A one-shot-color stack is calibrated the same way, on its own linear RGB
pixels, through its mosaic-canvas solve or its reference-frame solve carried
through its layout. Its card preview is calibrated when the stack is built, and its
**View processing** calibrates before the stretch unless its **Color
calibration** switch is off. The stack's FITS stays as integrated. The
default stretch is linked, so the balance survives it. A view whose stretch
is set to unlinked stretches each channel on its own, and the card adds
`channels stretched separately`. The calibration settings, the reference
frame's solve and the Gaia catalog are part of the view's processing ID, so
a mono stack's processing IDs do not change. The card preview and the
processing each record the solve and catalog their calibration rested on.
When either changes, as when Gaia colors are installed or the reference
frame is solved again, the card shows `Out of date — Gaia colors were
installed; click Build current set to render the preview again`, or `…;
apply the processing again` for processing. **Build current set** renders the
card preview again from the stack's FITS without stacking again, unless the
channel's frames or settings changed too, in which case it builds the stack
again. A stack built before 0.12 keeps its uncalibrated card
preview until **Build current set** refreshes it or its view processing is applied.

The request's `processing.color_calibration` takes `enabled`,
`neutralize_background` (default true), and `white_reference`, either
`"solar"` (the default) or a Gaia color such as `{"bp_rp": 0.65}`. An RGB or
LRGB request without it is calibrated with the defaults. The manifest's
`color_calibration` records the gains, offsets, sky levels, both color fits,
and star counts, or the reason calibration was skipped. The FITS gets
`COLORCAL`, `CCWHITE`, `CCGAINR`, `CCGAING`, `CCGAINB` and `CCSTARS` cards.
The settings, the reference frame's solve, and the Gaia catalog file are part
of the job ID and the stale check, so a new solve or a newly installed catalog
makes a new preview and marks the old one out of date.

Installing Gaia colors runs in the background, like every catalog
installation, and shows in the header's job line with its progress. Settings
and the color cards update when it finishes.

### Edge crop

Registering one channel onto another leaves blank edges where that frame did
not reach. The **Edges** picker on each color card chooses what the composition
keeps:

| Choice | Keeps |
| --- | --- |
| Keep blank edges (default) | the whole reference grid, as earlier releases produced |
| Trim to covered box | the box the covered pixels span |
| Trim to full coverage | the largest rectangle every channel covers in full |

Dithered channels overlap in a rectangle, so the covered box is enough for
them. A meridian flip or a rotator leaves uncovered corners inside that box,
and only full coverage removes them. Pick full coverage when a later step
cannot handle `NaN`.

The crop is chosen before normalization, so every channel is scaled from the
same patch of sky and a bright edge that the crop discards cannot set a white
point. The downloadable FITS moves `CRPIX` onto the cropped grid and records
that origin in `SEIZACRX`/`SEIZACRY`, so the preview keeps the reference plate
solution. The choice is part of the job ID: each crop keeps its own cached
artifact, and applying a processing stack retains the crop the card is showing.

A completed card reports the kept size and the share of the grid retained. When
one channel's coverage sits far enough from the others to look like a pointing
error rather than dither, the card says which: that channel bounded the crop, and
reshooting or dropping it recovers the field. The server logs the same warning.

| Standard SHO | Foraxx SHO |
|:--:|:--:|
| ![Real Gulf of Mexico standard SHO preview built from cached H-alpha, OIII, and SII stacks](stack-narrowband-sho-real.jpg) | ![Real Gulf of Mexico Foraxx SHO preview built from the same cached channel stacks](stack-color-real-previews.jpg) |

Both previews above come from the same six accepted Gulf of Mexico (NGC 7000)
acquisitions: two each in H-alpha, OIII, and SII. Switching palettes reuses the
three registered mono artifacts; it does not repeat their integrations.

The expanded color card shows the complete phase ledger plus independent input
and output stretch lanes. Each lane can add, remove, and reorder stages;
**Apply processing stack** creates a new content-addressed preview while
**Revert edits** restores the last rendered configuration.

![Real Gulf of Mexico narrowband background extraction diagnostics and ordered stretch editor](stack-background-real.jpg)

This real Foraxx SHO run retained 73 of 96 H-alpha samples, 78 of 96 OIII
samples, and 95 of 96 SII samples. The rejected locations contain excess noise
or nebular structure that should not influence the fitted sky surface.

Color cards retain the compact loading/status strip directly below the image.
Its determinate total covers, in order, source loading, channel registration,
every enabled channel deconvolution, every RC-Astro step, one background fit
and one correction per channel, aligning each channel to the reference,
per-input normalization, every input stretch stage, composition,
every output stretch stage, FITS writing, full-size rendering, screen rendering,
and artifact publication. When extraction or deconvolution is disabled, its
phase is retained as explicitly skipped. **Pipeline phases** preserves each
phase's completed, skipped,
reused, or failed state and identifies the active role and stage in the live
label. A failed fit stops the build and says which input role failed; disable
extraction or adjust the sampling controls to retry. **Inspect** opens the same
native-size pan/zoom inspector as a mono stack. **FITS** downloads the full RGB
result for further inspection. A color result is marked **Out of date**—but
remains viewable—when any source channel stack is rebuilt, a cached artifact
goes missing, or the Seiza/background/color-processing cache version changes.

## Output, caching, and invalidation

Each group produces a default display-stretched PNG no larger than 2400 pixels
on its longest side, a native-resolution stretched PNG for interactive
inspection, and an unstretched, source-resolution, 32-bit floating-point FITS.
Applied stretch variants live beside separate configuration and resolved-plan
manifests. A JSON provenance manifest describes the stack job. Seiza sees the original star profiles
during integration, and its incremental accumulator keeps memory bounded
independently of frame count. A conservative memory estimate is checked against
the server worker policy before integration starts. Full-size PNGs and FITS
downloads stream from disk rather than buffering the full artifact in server
memory.

Artifacts live below the database cache directory:

```text
<cache>/<database>/stack-previews/<job-id>/
  manifest.json
  group-0.png
  group-0-original.png
  group-0.fits
  group-1.png
  group-1-original.png
  group-1.fits
<cache>/<database>/stack-previews/stretch/<processing-id>/
  manifest.json
  preview.png
  preview-original.png
<cache>/<database>/stack-previews/deconvolution/<restoration-id>/
  manifest.json
  deconvolved.fits
<cache>/<database>/stack-previews/latest-project-<project-id>.json
<cache>/<database>/stack-previews/color-inputs/<input-id>/
  manifest.json
  red.fits
  green.fits
  blue.fits
<cache>/<database>/stack-previews/color/<color-job-id>/
  manifest.json
  preview.png
  preview-original.png
  color.fits
<cache>/<database>/stack-previews/color/latest-project-<project-id>.json
<cache>/<database>/stack-previews/artifact-searches/<search-id>/
  manifest.json
  image-<image-id>.png
```

The content-addressed job ID includes the database/project, exact ordered
inputs and grouping, grades, quality scores and regrade reasons, source path
fingerprints, matched calibration fingerprints, an explicit PSF Guard
cache-policy version, Seiza stacking output version, processing parameters,
and preview format. Seiza solver, FITS, satellite and background versions come
from the resolved Cargo lockfile at build time, so dependency updates also
refresh their cache provenance. Restoration and prepared
color-input caches use narrower keys so display-only edits can reuse earlier
linear work. Repeating an unchanged request loads the persistent result. A
rebuild bypasses that lookup and atomically replaces the PNG, FITS, and
manifest. The per-project latest index is also written atomically and is
updated only for successfully completed groups. Each run receives a distinct
artifact revision in its download/display URLs so clients cannot mistake an
immutable cached response for the rebuilt output.

## Deliberate limits

- Calibration selection is automatic and conservative. There is not yet a UI
  for forcing a different master set.
- The retained FITS is a quick-look integration, whether calibrated or not. It
  is not a final science product.
- RGB and LRGB color is calibrated against Gaia broadband colors, not
  spectrophotometrically; narrowband color is a visual channel combination.
  There is no custom mixing
  matrix UI or arbitrary cross-target integration. Mosaic integration uses
  demosaiced frames; ordinary stacks also support Bayer drizzle.
- Color frames are demosaiced with VNG. Seiza also offers MHC and bilinear,
  but PSF Guard's own replay cannot yet choose a demosaic, so the setting
  waits for Seiza to expose one. RC-Astro star removal runs on
  mono stacks or linear color inputs, not on an already-stretched composite.
- Deconvolution requires a user-supplied FWHM and one circular Gaussian PSF for
  the whole channel. It does not estimate a PSF, vary it across the field, or
  replace a final scientific restoration workflow.
- Satellite predictions and image-detail overlays are not applied to a stack.
  They describe individual shutter intervals, while one preview represents
  several exposures.
- Source-artifact search detects local differences between registered inputs.
  It does not label the cause, replace full-frame quality analysis, or change a
  catalog grade.

## HTTP API

Fused projects are not part of one database, so their endpoints have no
database slug:

```text
GET    /api/fusion/projects
POST   /api/fusion/projects
GET    /api/fusion/projects/{id}
PUT    /api/fusion/projects/{id}          (with the revision that was read)
DELETE /api/fusion/projects/{id}
POST   /api/fusion/projects/{id}/fuse
POST   /api/fusion/projects/{id}/stop
POST   /api/fusion/projects/{id}/dismiss  (leaves projects and targets out on purpose)
GET    /api/fusion/candidates?catalog={db}&project_id={project}
POST   /api/fusion/match                  (matches targets; saves nothing)
GET    /api/fusion/together?projects={db}:{project},{db}:{project}
GET    /api/fusion/uses?catalog={db}&project_id={project}[&image_id={image}]
GET    /api/fusion/stacks/{stack}/image[?size=screen|original]
GET    /api/fusion/stacks/{stack}/fits
```

`match` takes `projects` and, optionally, `mosaic`: `true` matches the targets
as the panels of one mosaic. `together` is for projects that belong together,
such as a plan's on each rig. It returns the `fused` projects that use them,
the one with the most of them first; `left_out`, the projects that no fused
project has; and `left_out_targets`, the targets that the first fused
project's rigs have and it does not.

A fused project and each of its targets have a `number`. The stack preview,
color preview and PSF Studio picture endpoints below also work for fused
projects: use `fusion` as the database slug and the numbers in place of the
project and target ids. A mosaic's target is the project's number with a minus
sign. Other endpoints answer `404` for `fusion`.

The grid uses these per-database endpoints:

```text
GET  /api/db/{db}/projects/{project}/processing-settings
PUT  /api/db/{db}/projects/{project}/processing-settings
POST /api/db/{db}/projects/{project}/stack-previews
GET  /api/db/{db}/projects/{project}/stack-previews/latest
GET  /api/db/{db}/projects/{project}/stack-previews/{job}
GET  /api/db/{db}/stack-previews/{job}/{group}/preview[?size=screen|original]
POST /api/db/{db}/stack-previews/{job}/{group}/stretch
GET  /api/db/{db}/stack-previews/{job}/{group}/stretch[?v=revision]
DELETE /api/db/{db}/stack-previews/{job}/{group}/stretch[?v=revision]
GET  /api/db/{db}/stack-previews/{job}/{group}/fits
GET  /api/db/{db}/stack-previews/{job}/{group}/telescopes/{telescope}/fits
GET  /api/db/{db}/stack-previews/{job}/{group}/snr
GET  /api/db/{db}/projects/{project}/stack-previews/osc
PUT  /api/db/{db}/projects/{project}/stack-previews/osc/modes   (202; the split runs as a job)
GET  /api/db/{db}/projects/{project}/stack-previews/color
POST /api/db/{db}/projects/{project}/stack-previews/color
GET  /api/db/{db}/projects/{project}/stack-previews/color/{job}
GET  /api/db/{db}/stack-previews/color/{job}/preview[?size=screen|original]
GET  /api/db/{db}/stack-previews/color/{job}/fits
GET  /api/db/{db}/stack-previews/{job}/{group}/calibration-masters?revision={revision}
GET  /api/db/{db}/stack-previews/{job}/{group}/calibration-masters/{master}/preview?revision={revision}
GET  /api/db/{db}/stack-previews/{job}/{group}/calibration-masters/{master}/fits?revision={revision}
GET  /api/db/{db}/stack-previews/color/{job}/calibration-masters?revision={revision}
GET  /api/db/{db}/stack-previews/color/{job}/calibration-masters/{master}/preview?revision={revision}
GET  /api/db/{db}/stack-previews/color/{job}/calibration-masters/{master}/fits?revision={revision}
POST /api/db/{db}/stack-previews/calibration-masters/generation-status
POST /api/db/{db}/stack-previews/{job}/{group}/artifact-searches
POST /api/db/{db}/stack-previews/color/{job}/artifact-searches
GET  /api/db/{db}/stack-previews/artifact-searches/{search}
GET  /api/db/{db}/stack-previews/artifact-searches/{search}/crops/{image}
GET  /api/db/{db}/stack-previews/stretch/{stretch}/preview[?size=screen|original]
GET  /api/db/{db}/stack-previews/stretch/{stretch}/fits
GET  /api/db/{db}/stack-previews/rc-astro/{id}/fits[?stars=true]
GET  /api/settings/stacking
PUT  /api/settings/stacking
```

Project processing settings use `{ "split_exposure_groups": false }`. Writes
require editor access. `process_folder` is one name below the database's
process directory, cleaned when masters are saved. The stacking settings
carry `automatic_previews`, `arrival_delay_minutes`, `grade_delay_minutes`,
`build_new_channels`, `new_channel_window_days` (0 for any age, up to
3650), and `reapply_processing` (true by default), with
`default_new_channel_window_days` in the response; a PUT may omit a delay,
the new-channel switch, the window, or `reapply_processing` to keep it, and
needs editor access like the other server-wide settings. This is a catalog
setting, not a per-build request flag. Image and mono stack-group responses
include nullable `exposure_group` metadata with an opaque `key`, a display
`label`, and `min_seconds`/`max_seconds`. Unknown exposure has null bounds.

The color catalog's `source_candidates` lists every usable mono input with
its role, exposure group, and exact artifact reference. Color build requests
may specify `input_sources`, keyed by role:

```json
{
  "target_id": 42,
  "kind": "rgb",
  "input_sources": {
    "red": { "job_id": "<mono-job>", "group_index": 0, "artifact_revision": "<revision>" }
  }
}
```

An omitted role resolves automatically only when it has one usable candidate.
The UI supplies exact `input_sources` for each automatic exposure-band card;
the API does not infer an exposure band from the target and role alone.
Selected sources must belong to the same project and target, match the role,
and still have the selected revision. The worker checks again after waiting
in the queue. Color latest results have a `source_family_key` so distinct
exposure combinations remain separate when individual mono stacks rebuild.

Master previews return `202` while queued and use the shared generation-status
poller. They accept `size=screen|original`, `midtone=0.01..0.99` (default `0.2`),
and `shadow=-10..0` (default `-2.8`). Catalog responses supply opaque master IDs
and database-scoped preview and FITS URLs; clients never supply file paths.

The stretch GET returns the selected cached preview or `null`. DELETE clears
the selection and returns `204`. Send the displayed artifact revision as `v`
on GET, POST, and DELETE; a changed revision returns `409`. An initial POST
selects the requested processing. After `202`, repeat with `poll=true` to read
progress without changing the selection or starting a new job. A `202` body
is `{ "pending": true, "queued": true, "stage": "Waiting for the stack build
of M44 · Ha to finish", "waiting_for": "the stack build of M44 · Ha",
"queue_position": 0 }` while the run waits for the stack worker, and
`{ "pending": true, "queued": false, "stage": "RC-Astro BlurXTerminator",
"fraction": 0.42 }` once it runs; `fraction` is absent while waiting and for
steps that cannot say. A run a person stopped answers `400` with
`Processing was stopped` on the next poll. Cached
responses include `request`, the full stretch/deconvolution/RC-Astro settings
needed to restore the editor. While a refreshed stack's processing is being
re-applied, GET returns the previous stack's result with `reprocessing`:
`{ "state": "waiting" | "queued" | "running" | "failed", "from_revision": …,
"run_id": …, "error": … }`; `run_id` is the run's `job_id` in
`GET /api/stack-activity`. A result the stack has for itself has no
`reprocessing`.

Named processing setups are global rather than per-database:

```text
GET    /api/processing-setups
POST   /api/processing-setups
POST   /api/processing-setups/import
DELETE /api/processing-setups/{name}
PUT    /api/processing-setups/{name}/default
DELETE /api/processing-setups/{name}/default
```

The save body is `{ "name": "Deep SHO", "kind": "view" | "color",
"settings": { ... } }` with settings shaped exactly like the matching build
request fragment above. The GET response is also the export document: the
import endpoint accepts it verbatim and replaces setups of the same name. It
also carries `default_color`, the name of the default Color setup (`null`
when none is marked), and `default_color_processing`, the pipeline new color
previews start from, with a stretch for every channel. `default_view` is the
name of the default View setup (`null` when none is marked). The import ignores
all three; its response counts the setups `imported`, `replaced`, and `skipped`
(an unedited Default, whose timestamps are 0, when this install already has
that name). `PUT …/default` marks a setup as the default of its kind and
returns the list; it needs an editor, like the other changes. `DELETE
…/default` clears the default View setup; it answers `404` when the setup is
not the default and `409` for the default Color setup, which another Color
setup must replace. Deleting the default Color setup also answers `409`.
While the default View setup is applied to a channel's first stack, that
entry of `GET …/stack-previews/latest` has `default_setup`: `{ "name": …,
"state": "waiting" | "queued" | "running" | "failed", "run_id": …,
"error": … }`. A stack build's `color_defaults` is the pipeline a target's
first color preview gets; the page sends `default_color_processing`, and an
automatic refresh reads the same value from the setups file.

The POST body is `{ "image_ids": [...], "accepted_only": false, "force":
false, "order": "capture" | "quality" }`; `order` defaults to `capture`.
Status responses contain the group counters, captured image/grade
snapshot, and complete per-frame decision records used by the UI. The latest
endpoint returns the durable last-successful result for each target/channel.
The color catalog reports role/palette availability and durable results. Its
POST body is `{ "target_id": 42, "kind": "rgb", "force": false,
"processing": { "background_extraction": { "correction_mode": "subtract",
"strength": 1.0, "config": { "model": { "kind": "automatic",
"max_degree": 2, "ridge": 1e-8, "rbf_smoothing": 0.01,
"max_control_points": 192, "allow_radial_basis": false,
"minimum_improvement": 0.08 },
"samples_per_axis": 12, "sample_radius": null, "search_steps": 4,
"sample_rejection_sigma": 3.5, "fit_rejection_sigma": 3.0,
"fit_rejection_iterations": 3, "border_fraction": 0.03 } },
"input_deconvolutions": { "red": { "psf_fwhm_pixels": 3.1,
"iterations": 4, "amount": 0.35, "noise_fraction": 0.001,
"max_correction": 2.0 } },
"input_stretches": { "red": [{ "model": { "type": "auto-mtf",
"target_median": 0.2, "shadows_clip": -2.8 }, "color_strategy": "linked" }] },
"output_stretches": [] } }`,
`{ "target_id": 42, "kind": "lrgb", "force": false }`, or
`{ "target_id": 42, "kind": "narrowband", "palette": "foraxx-hoo",
"force": false }`. Omitting `processing` retains the earlier linear quick-look
behavior for API compatibility. The optional `"crop"` field takes `"none"`
(the default), `"bounds"`, or `"inscribed"` and trims the result to the area
every channel covers; a completed job reports `crop_report` with the kept
region, the retained fraction, and each channel's coverage. Clients cannot submit `protected_regions`;
the server derives them from fresh plate-solve evidence. Mono stretch POST
bodies use Seiza's tagged model shape, for
example `{ "model": { "type": "percentile-asinh", "black_percentile":
0.01, "white_percentile": 0.995, "strength": 8.0 }, "color_strategy":
"luminance-preserving", "deconvolution": null }`. Replace `null` with the
same deconvolution object shown above to opt in.

Both artifact-search POSTs take the displayed artifact revision and a region
in stack-image pixels:

```json
{
  "artifact_revision": "<revision>",
  "region": { "x": 1200, "y": 800, "width": 96, "height": 64 }
}
```

The response points to an asynchronous search. Poll its GET endpoint until the
state is `completed` or `failed`; completed results include immutable crop
URLs and per-frame outlier evidence.

Automatic continuum validation separately inspects isolated stellar candidates
excluded for clipping/saturation. They never train the fit. Every inspected
clipped profile must be measurable and below the same absolute residual limit;
reports show their count and worst residual. A clean unsaturated held-out sample
cannot conceal a clipped core or ring. This checks observed residuals and does
not reconstruct clipped flux.

### Reduce RGB stars

Open a narrowband card's **Processing stack → Combine and restore stars** and
adjust **RGB star reduction**.
It applies when **Stars** resolves to RGB, after BXT/NXT, Gaia calibration and
SXT extraction. Keep 0 for the original extracted stars; start around 0.3–0.4
for a gentler star field. Higher amounts draw each star smaller about its
center, up to half its size at 1, dim bright cores more than faint stars, and
fade out the faintest stars. Each star keeps its profile and the star layer's
colors. The starless nebula and linear downloads are unchanged.

BXT's **Sharpen Stars** and **Adjust Star Halos** remain independently
configurable under **RGB star processing** (or **RGB branch processing** on a
combined card). Star reduction changes the restored display layer after
extraction. Changing its amount reuses RGB preparation/SXT caches and rebuilds
the final composition. It does not affect native narrowband stars or the
retained broadband stars in natural RGB/LRGB recipes.

Flux calibration also requires exact `continuumCoefficients` snapshots in each
plan's reference order. The server rejects a changed fit/manual coefficient
before exporting flux: retained source revisions do not establish that the
previous residual zero levels still apply. Update the explicit zero-level
calibration and coefficient snapshots when the subtraction model changes.
