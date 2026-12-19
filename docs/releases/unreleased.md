# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- An automatic job you pause from the activity menu, such as quality
  analysis or preview generation, stays paused after you edit the
  database in Settings. Before, editing the database or changing its slug
  let the job run again.
- The calibration page filters frames by the reason they were graded
  for, such as **Too dim**, and **Keep out all** keeps out every frame a
  grade or reason filter shows, on every page, after you confirm the
  number. `psf-guard move-rejects --calibration` moves the files of frames
  kept out by hand into the reject archive, and `restore-rejects
  --calibration` brings them back.
  ([#1335](https://github.com/theatrus/psf-guard/issues/1335))
- Night details compare a night with its forecast once the night has
  begun. **Planned and captured** lists each target and filter with the
  frames planned, captured, accepted, rejected and not yet graded, and
  marks what was missed or not planned. **Time between exposures** shows
  the gaps between exposures and the breaks of 15 minutes or more; for a
  Director rig it lists how long centering, filter changes and dithers
  took and how much time no step explains. PSF Guard saves a night's
  forecast whenever it plans the night before dusk.
  ([#1303](https://github.com/theatrus/psf-guard/issues/1303))
- A locked panel in a plan's framing shows the angle its target is planned
  at beside the angle its frames were shot at. When they differ by more
  than a degree, **Plan at the shot angle** sets the target to the shot
  angle at the next activation. The frames stay with the target, and
  Sequence stops grading them as **Rotation off plan**.
  ([#1302](https://github.com/theatrus/psf-guard/issues/1302))
- Night forecasts can use each rig's own step times. Under **Settings →
  Rig setup › Limits and delivery › Forecast timings**, set the download
  time per exposure, the dither, target change and filter change times, and
  an autofocus run with its interval; set them for every rig or a site in
  observing preferences. Forecasts and hours owed use them in place of the
  fixed 15 s per exposure, and the night's panel lists the times used.
  ([#1304](https://github.com/theatrus/psf-guard/issues/1304))
- Each filter can dither at its own interval under Director. Set **Dither
  every** on a template in **Settings → Presets → Exposure templates**, or
  on a rig's own template; leave it blank to use the project's or the
  Director Session's interval, or enter 0 to turn dithering off for the
  filter. While the Director Session dithers, each exposure uses its
  template's interval. Before, Director used the session's interval for
  every filter. Night forecasts now count dithers for each filter
  separately, as the plugin does.
  ([#1301](https://github.com/theatrus/psf-guard/issues/1301))
- You can set Target Scheduler's **Flats handling** once for every project
  on a rig, a site or all rigs, beside the other scheduling defaults. In
  **Settings › Rig setup › Limits and delivery**, set it, save, and click
  **Apply** to write it into every project in the rig's database, including
  projects with no frames yet. Projects PSF Guard creates take the value too.
  The choices now match Target Scheduler's: **Within 10 days** and
  **Within 14 days** are offered, and a project's own editor lists cadences
  in days, not sessions. An MCP client with write access can now save these
  defaults with `save_preferences`.
  ([#1305](https://github.com/theatrus/psf-guard/issues/1305))
- **Rigs › Live** lists a problem when a rig's Sync plugin sends captures
  but has not pulled planning for three days, when a Director rig calls in
  but has not pulled its program for six hours, and when a plugin is paired
  twice or not at all. **Open Rig setup** goes to the pairings, where you
  can remove a stale one. **History** shows when the Sync plugin last pulled
  planning and grades. The MCP server's `get_live` returns the same, and
  `remove_pairing` removes a stale pairing.
  ([#1308](https://github.com/theatrus/psf-guard/issues/1308),
  [#1309](https://github.com/theatrus/psf-guard/issues/1309))
- **Rigs › Live** shows each rig as a card with the newest light in its
  database. Click the preview to open the light in **Images**. Each card
  also shows what the rig is doing, the light's guiding RMS, camera
  temperature, star count and HFR, a chart of HFR and guiding over the
  night, and the rig's problems. A new light appears within a minute of the
  server receiving it. Click **Table** to see the rigs as rows, as before.
  ([#1320](https://github.com/theatrus/psf-guard/issues/1320))
- In Settings, a rig's pages, **Sites** and **Exposure templates** use the
  full width of Settings, which stays centered on a wide screen. Before, they
  sat in a narrow column at the left. When the rig's page is narrow, **Rig
  setup** lists its sections in a row of tabs above the section, so the
  **Target Scheduler templates** table shows every column on a laptop
  screen. In a narrower window the table scrolls sideways in its own box.
  ([#1300](https://github.com/theatrus/psf-guard/issues/1300))
- A project's Target Scheduler settings include **Smart exposure order**,
  which you can turn on or off there. The MCP server's
  `get_project_scheduler` and `list_projects` tools, and the matching API
  routes, return `smart_exposure_order`; `list_projects` also returns
  `flats_handling`. `update_project` now refuses a setting it does not know,
  and its message shows the field name, so a misspelt setting no longer
  answers `updated` while changing nothing.
  ([#1306](https://github.com/theatrus/psf-guard/issues/1306))
- The MCP server's `list_projects` tool and the API's
  `GET /api/db/{db}/projects` and `/projects/overview` now list every
  project, including active projects with no frames yet. Before, they left
  those projects out, though rig scheduling counted them. Add
  `with_frames=true` to list only projects with captured frames, as PSF
  Guard's own pages still do. A project page in Planning that cannot be
  planned no longer says a project with no frames is missing from the
  catalog. ([#1307](https://github.com/theatrus/psf-guard/issues/1307))
- A new **Black point** in PSF Studio starts from the sky of what it
  changes instead of at 0.1. PSF Studio measures the sky just before the
  step and sets **Amount** below it, so the sky darkens and only a few of
  every thousand of its pixels become black. Before, 0.1 often turned
  most of a stretched sky black. A sky already at black gives 0; a sky
  that cannot be measured still gives 0.1.
- Darks from one session no longer read as stray light or noisy because
  their level drifts by a few ADU. The **Dark stray light** limits are now
  Suspect 2 and Poor 4 of the quietest dark's pixel spread, up from 0.5 and
  1, and a rise of fewer than five sample steps (5 ADU in 16-bit data) is
  never flagged. A dark's noise is flagged only when it adds at least one
  sample step to its peers' median. Darks where light got in, such as darks
  shot as dawn came, are still graded Poor. The server measures every bias
  and dark once more and grades them again. A limit you set yourself in
  **Settings › Processing › Calibration** keeps its value. Before a dark
  has a grade, master building now leaves it out only when it is past the
  rig's Poor limit for stray light.
  ([#1288](https://github.com/theatrus/psf-guard/issues/1288))
- Images, Sequence and Stacks show every light in the catalog. Before, they
  stopped at 10,000, so a catalog with more lights left the rest out of
  Images with no project chosen. PSF Guard now reads the lights in pages of
  5,000. When Images shows more than 2,000 cards, it draws only the cards
  near the part of the page you can see, so a catalog of 20,000 lights
  scrolls without the browser running short of memory.
  ([#1290](https://github.com/theatrus/psf-guard/issues/1290))
- A calibration frame's findings give the number each check compared it
  with. A dark's noise is compared with its peers without stray light,
  which can come from other nights, so a dark whose noise looks close to
  the Session column can still be graded noisy. The finding now reads, for
  example, `noise 1.52 times the median of 3.95 among its peers without
  stray light`. Grades already stored gain the number the next time the
  server starts. See
  [What is judged](../CALIBRATION_LIBRARY.md#what-is-judged).
  ([#1288](https://github.com/theatrus/psf-guard/issues/1288))
- **Settings › Databases** can fix every target's stored position at once.
  Click **Check target positions** to list the targets stored away from
  where their frames' plate solves agree, then click **Move *N* targets**
  to move them all. Each target keeps its frames, grades and exposure
  plans, and frames rejected as off target return to Pending when their
  own plate solve agrees. Before, you opened a frame of each target and clicked **Fix
  target position** one at a time. See
  [Fix every target's position at once](../ASTROMETRY_QUALITY.md#fix-every-targets-position-at-once).
  ([#1219](https://github.com/theatrus/psf-guard/issues/1219))
- A plan that follows its Target Scheduler project names later panels as
  the targets are named now. After you rename a mosaic's targets in Target
  Scheduler from `M31 Panel 1` and `M31 Panel 2` to `M31 A` and `M31 B`,
  the next panel you add in the planner is `C`, where it was `Panel 3`.
  See [Names from Target Scheduler](../DIRECTOR.md#names-from-target-scheduler).
- A collaboration's targets are named for their panels. A mosaic's target
  takes the target's name and the panel's number, as in `M31 Panel 3`, with
  panels counted from 1 as the collaboration and its N.I.N.A. plugin count
  them. A project of a single field takes the target's name alone. The
  **Collaboration** pages show the same numbers, which were counted from 0
  before. At the next activation, targets that an earlier version named
  `M31 panel 2` are renamed, and the preview lists each rename. With
  **Activate on the rig** on, the next automatic activation renames them
  without a preview. Frames already shot keep their file names, and
  N.I.N.A. saves later frames under the new name. A target you renamed
  yourself keeps its name. See
  [Collaboration Sign-In](../DIRECTOR.md#collaboration-sign-in).
- PSF Studio names a filter's several stacks for the exposure length of
  their frames. A target with H-alpha stacked from 300 s frames and from
  60 s frames opens as **Ha 300 s** and **Ha 60 s**, where the second
  stack read **Ha 2**. The layers that show a stack take its name, and a
  layer you named keeps yours. Stacks with no recorded length, such as
  master lights made in another program, are still numbered. A further stack's
  **Stack** row now lists that stack's own frames, exposure and file,
  where it showed none. Changing the color of a layer that shows a stack
  you renamed, or a comet stack, no longer puts the numbered name back on
  the layer. See
  [A target with several stacks of one filter](../../studio/README.md#a-target-with-several-stacks-of-one-filter).
- A PSF Studio picture's page in PSF Guard adds a **Pixel math** step and
  changes its expressions: one for red, green and blue or one for each,
  the **Result**, and a **Template** to start from. Until now the page
  showed the step with no controls, and its expressions could be changed
  only in PSF Studio. An expression that cannot run is refused with what is
  wrong, and the picture stays as it was. See
  [Write pixel math on a picture's page](../STACKING_PREVIEWS.md#write-pixel-math-on-a-pictures-page).
- PSF Guard and PSF Studio use Seiza 0.73.
  - A frame whose header records an exposure of zero (`EXPTIME = 0`)
    keeps the exposure its other header cards give, so it stacks and
    matches darks by that exposure.
  - A light taken after a meridian flip can be calibrated with a flat
    taken before the flip, when the two record opposite pier sides.
    Before, the flat was refused as turned half a turn from the light.
  - Seiza's stacking output changed again, so stacks, calibration masters
    and color previews are made again the next time they are needed.
    Update every remote worker to this release too.
- PSF Guard and PSF Studio use Seiza 0.72.6.
  - A wide mosaic's background drifts less from one side to the other,
    and panels that overlap only a little keep even coverage where their
    brightness differs.
  - PSF Studio's Seiza star removal reads the deepest star catalog
    installed, so a catalog to magnitude 17 is used when the standard one
    to magnitude 13 is installed beside it. A star removal runs again
    after a deeper catalog is installed.
  - Star detection, and the star measurement the sharpen model starts
    with, are several times faster, with the same results.
  - A wide-field mosaic keeps its lens correction in cases where Seiza
    used to drop it, and its panels register more closely where they
    overlap. A mosaic's build notes now show the part of the sensor where
    the lens fit is worst, a lens refinement that failed, and whether
    panel backgrounds will be matched.
  - Seiza's stacking output changed, so stacks, calibration masters and
    color previews made before this update are made again the next time
    they are needed. Update every remote worker to this release too: a
    worker running an older PSF Guard is not given stacking work until it
    is updated, though it still runs processing tools.
  - Gaia DR4 catalogs now download from one place. Your installed catalogs
    stay as they are, and a file already in the download cache is not
    downloaded again.
- On a Mac with Apple silicon, the Seiza noise model and sharpen model can
  run on the GPU and the Neural Engine at once, which is faster than the
  GPU alone. Turn on **Use the GPU and Neural Engine together** in
  **Settings › Processing › Processing tools** for the server, in the
  desktop app's worker settings (or `--both-engines`) for a worker, and
  under **Settings › Models** in PSF Studio. The setting is off by
  default. Bright star cores can differ by about 1% from a run on the GPU
  alone, and steps that use a model run again after you change it. See
  [Run the models on the GPU and Neural Engine together](../STACKING_PREVIEWS.md#run-the-models-on-the-gpu-and-neural-engine-together).

- Color calibration can measure against Gaia DR4, in PSF Guard's previews
  and in PSF Studio. With a Gaia DR4 sky cell or `gaia-dr4.bin` in the
  catalogs folder, calibration uses stars to G 17 in place of G 13, which
  gives a picture with a narrow field several times as many stars to
  measure. Gaia colors is still used for a picture the DR4 files do not
  cover. The calibration line shows `Gaia DR4 stars` when DR4 was used.
  DR4 stars are measured where they were on the date the picture was
  taken, so stars that move quickly across the sky still match.
  To install the sky cell a picture lies in, click **Check Gaia DR4** on a
  preview card's calibration line or on PSF Studio's Color calibration
  step, then **Download Gaia DR4**; the button shows the size first. See
  [Calibrate against Gaia DR4](../STACKING_PREVIEWS.md#calibrate-against-gaia-dr4).
  After this update PSF Guard composes each color preview again the first
  time it is opened.
- PSF Guard's Settings now installs Gaia DR4 catalogs. **Catalog package**
  lists **Gaia DR4, smaller set** (stars to magnitude 13, about 2 GB),
  **Gaia DR4, bigger set** (to magnitude 17, about 18 GB) and **Gaia DR4
  stars to magnitude 20** (about 12 GB) ahead of the Gaia DR3 packages,
  which are still there under names that begin with Gaia DR3. A new
  installation starts with the smaller Gaia DR4 set selected. PSF Guard
  reads Gaia DR4 catalogs before Gaia DR3 catalogs, so your installed
  catalogs keep working until you install a Gaia DR4 package.
- PSF Studio now installs its Gaia catalogs from Gaia DR4. **Gaia DR4
  catalogs** in Settings installs the star catalog, the blind index, Gaia
  photometry and the star distances as one set, in two sizes: the smaller
  set holds stars to magnitude 13 (about 1.6 GB) and the bigger set to
  magnitude 17 (about 17 GB). A narrow field needs the bigger set. PSF
  Studio reads an installed set before Gaia DR3 catalogs. Your Gaia DR3
  catalogs keep working until you install a set, and stay on the computer
  afterwards. Each of the four catalog rows can still install its Gaia DR3
  catalog with **Install Gaia DR3**. **Install stars to magnitude 20** adds
  the deepest Gaia DR4 star catalog for plate solving, about 12 GB. See
  [Choose a smaller or a bigger set of Gaia DR4 catalogs](../../studio/README.md#choose-a-smaller-or-a-bigger-set-of-gaia-dr4-catalogs).
- Images and Sequence scroll more smoothly in Safari and the macOS app,
  most of all with simplified cards.
- PSF Studio can make a mask of a dust cloud or a nebula that is nearer or
  farther than a picture's main nebula, so you can process each one
  separately. Click **From depth** in the **Masks** section. Each depth
  plane shows its distance, from the object catalog and Gaia's star
  distances. See
  [Make a mask of a cloud in front of the nebula or behind it](../../studio/README.md#make-a-mask-of-a-cloud-in-front-of-the-nebula-or-behind-it).
- PSF Studio can make a fly-through video of a picture: the camera flies
  toward the nebula while the stars pass at their measured distances and
  a dust cloud in front moves across it. Click **Video** in the top bar,
  set the stops the camera visits or click **Plan a tour**, then export
  an H.264 or HEVC file, or PNG frames. An HDR picture can also be
  exported as an HDR video (HDR10), which keeps the highlights brighter
  than white. On macOS and Windows a video file needs nothing installed:
  PSF Studio writes it with the computer's own encoder, and uses ffmpeg,
  when it is installed, for a video that encoder cannot write. On Linux a
  video file needs ffmpeg. The preview plays at the video's frames a
  second and, on an HDR display, shows an HDR picture's highlights
  brighter than white. See
  [Make a fly-through video](../../studio/README.md#make-a-fly-through-video).
- On a video's timeline, drag a block to change a stop's or key frame's
  place, a block's left edge to set the time the video takes to reach it,
  and its right edge to set the time the video stays. See
  [Change the stops on the timeline](../../studio/README.md#change-the-stops-on-the-timeline).
- An assistant that drives PSF Studio can plan a video from the picture
  itself. It can list the parts of the picture with the most detail, the
  catalog's objects on it, and the parts a processing step changes most,
  and it can plan a fly-through tour of places it chooses. See
  [Let an assistant plan a video](../../studio/README.md#let-an-assistant-plan-a-video).
- PSF Studio can make a video of how a picture was processed: the stacked
  picture, the picture after each step, then the finished picture. Click
  **Video** in the top bar, then **Steps**. A step of one input or one
  layer is shown on that input or layer, as the canvas shows it while you
  edit the step, or on the whole picture if you choose. Each key frame
  can have a title and a closer view, and one step's picture fades or
  wipes into the next. The video exports as H.264, HEVC, HDR for an HDR picture, or PNG
  frames. See
  [Make a video of the processing steps](../../studio/README.md#make-a-video-of-the-processing-steps).
  A key frame shows the picture before its step and then with it, so you
  see what a stretch did: the input before its stretch is shown as it
  is, nearly black, and then stretched. A key frame of sharpening,
  deconvolution or noise reduction starts magnified 4 times, so the
  detail the step changed shows. A picture with many steps starts with
  its steps grouped into edits, and **Key frames** chooses the grouping.
  The video lists each step's changed settings above the title. A step
  you changed is shown as it was added, then once more for each changed
  setting, with the value moving to yours as the picture changes.
  **Step settings** chooses which settings are listed, and **Each changed
  setting** turns the extra key frames off. Once the pictures are drawn,
  PSF Studio measures how much each step changes the picture. A magnified
  key frame then centers the part the step changes most, and a step that
  changes little gets a short key frame.
- A mosaic PSF Studio stacks from light frames is laid out around the
  panel nearest its middle, not the first panel by name, so the panels at
  the edges are stretched less. Studio chooses the panel from the lights'
  `RA` and `DEC` headers, for a mosaic of three or more panels, and Picture
  setup shows which panel it chose. A mosaic you already stacked keeps its
  layout. See [Stack a mosaic](../../studio/README.md#stack-a-mosaic).
- PSF Studio stacks one target's lights from several telescopes or cameras
  into one picture. For a filter with lights from more than one telescope,
  Studio stacks each telescope's lights on their own, then fuses the
  stacks: each counts by how sharp and how clean it is. Fusing needs the
  star catalog. To stack all of a filter's lights as one stack, as before,
  choose **Stack together** under **Lights from several telescopes**. See
  [Stack lights from several telescopes](../../studio/README.md#stack-lights-from-several-telescopes).
- PSF Studio opens a picture from two or more stack files of one channel,
  such as an H-alpha stack from each of two telescopes. Until now it asked
  you to remove one. Studio fuses the channel's stacks into one stack, each
  counting by how sharp and how clean it is, and Picture setup shows each
  file's share. You can also add a second stack to a channel of an open
  picture. Fusing needs the star catalog. See
  [Fuse several stacks of one channel](../../studio/README.md#fuse-several-stacks-of-one-channel).
- PSF Studio stacks folders that hold stacked images and no light frames,
  so a mosaic whose panels are already stacked can be joined into one
  picture. Until now it found no light frames in such folders. Studio
  stacks the stacked images as they are, with no calibration frames, and
  tells panels that share an `OBJECT` header apart by where they point.
  Folders with light frames are stacked from the light frames as before,
  and the start page shows how many stacked images it left out. See
  [Stack a mosaic from stacked panels](../../studio/README.md#stack-a-mosaic-from-stacked-panels).
- Each stack PSF Guard builds keeps a coverage map and a rejection map.
  Open **Coverage and rejection maps** on a stack's card to see how many
  frames reached each part of the stack, and how many samples the stack
  left out there. A stack built before this release has no maps until you
  rebuild it. See
  [Coverage and rejection maps](../STACKING_PREVIEWS.md#coverage-and-rejection-maps).
- PSF Studio shows a stack's coverage and rejection maps. Select an
  input's **Stack** row and look under **Maps**. A picture opened from a
  server downloads the maps with its stacks, and a stack PSF Studio built
  from light frames has its own. See
  [See a stack's coverage and rejection maps](../../studio/README.md#see-a-stacks-coverage-and-rejection-maps).
- In Images, Enter opens the frame the cursor is on when you press it right
  after an arrow key, and C compares that frame with the next. Either key
  could act on the frame the cursor had just left.
- PSF Studio shows and sets a hue to a tenth of a degree, such as 27.4°:
  a layer's **Hue**, the hue of a mask made with **Select a color**, the
  **Hue** of each part of a Color grading step, and the hue the color
  picker and the loupe show. A layer's color holds more than 8 bits, so a
  whole degree was coarser than the color it set. To set an exact hue,
  click the number on the slider, type it and press Return. See
  [Pick a layer's color](../../studio/README.md#pick-a-layers-color).
- PSF Studio removes stars with the Seiza star removal model, which needs
  no license. Install **Seiza star removal model**, about 60 MB, in
  Settings, then choose it as the tool of a **Star removal** step that
  runs before the stretch. The model removes the stars the star catalog
  lists over the picture, so it needs the star catalog and a plate
  solution, which Studio makes when the picture has none. **Halos kept**
  sets how much of a bright star's halo stays in the starless image. PSF
  Studio runs the model on its own computer; a PSF Guard server and its
  workers do not run it yet. See
  [Remove stars with the Seiza star removal model](../../studio/README.md#remove-stars-with-the-seiza-star-removal-model).
- The Seiza star removal model can give the halos of bright stars, the
  stars' diffraction spikes and the galaxies each as an input of its own.
  Turn on **Separate halos**, **Separate spikes** or **Separate galaxies**
  on the **Star removal** step and run the tools. PSF Studio adds an input
  for each, such as **Ha halos**, with a layer that adds it back, so you
  can hide, dim or adjust one part without the others. All three are off
  to start with. See
  [Keep halos, spikes and galaxies as inputs of their own](../../studio/README.md#keep-halos-spikes-and-galaxies-as-inputs-of-their-own).
- Images and Sequence act on the frame an arrow key moved to when the next
  key follows at once. Before, Space, Enter or a grade key pressed while the
  page was still drawing the move could act on the frame the cursor had just
  left. A large project made that gap longer.
