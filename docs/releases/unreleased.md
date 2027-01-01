# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Process new channel stacks automatically: save a **View processing** setup,
  then click **Make default** in **Settings → Presets → Processing setups**.
  PSF Guard applies it the first time each channel is stacked. Existing
  stacks keep their processing.
  [Choose a default setup](../STACKING_PREVIEWS.md#default-view-processing-setup).

- A plan's **Visibility** now shows
  [what tonight's moonlight costs](../DIRECTOR.md#what-moonlight-costs) each
  narrowband filter in extra exposure time. The values are measured from your
  rig's own scanned frames, so they match your site, camera and filters.

- A plan's **Exposures** show what each rig's accepted narrowband hours are
  worth [under a dark sky](../DIRECTOR.md#what-moonlight-costs), beside the
  hours themselves.

- On a rig that Director schedules, you can
  [skip a filter while moonlight costs too much](../DIRECTOR.md#limit-what-moonlight-costs),
  such as more than 3× the exposure. Limits are off until you set one. They need
  a Director plugin that supports them: an older plugin starts no new work from
  a plan with a limit.

- When the Moon rules out the rest of a plan until dawn, the night forecast
  now gives the Moon as the reason instead of **Nothing fits**.

- Color previews and PSF Studio can combine
  [channels of different binning](../STACKING_PREVIEWS.md#combine-channels-of-different-binning),
  such as 1×1 H-alpha with 2×2 OIII.

- Choose **View → Advanced query** in the image grid or Sequence to
  [edit your filters as a query](../QUERY.md). Compare frames with the
  median for a filter or find solved images covering a point. Pick fields
  from suggestions as you type. Close the editor to keep the query applied
  and make room for the images. Share the results by URL or use the same
  expressions from the command line, REST API or MCP.

- Windows Setup now uses Inno Setup. Updates keep your installation folder and
  desktop shortcuts. If you installed the MSI, Setup updates it through Windows
  Installer.

- PSF Guard recognizes connected mosaic grids with empty cells, including
  L-shaped fields. PSF Guard and Studio can save a partial mosaic when at
  least two panels contribute. The stack lists the panels left out and why.
  Studio can also update an existing mosaic when an entire panel has no
  lights left. Check the coverage before reusing crops and masks.
  [Check a partial mosaic](../STACKING_PREVIEWS.md#check-a-partial-mosaic).

- PSF Studio can [group mosaic lights by solved position](../../studio/README.md#stack-a-mosaic)
  when panel names are wrong or missing. Review calibration gaps by panel
  and [correct a filter](../../studio/README.md#correct-a-filter-before-stacking)
  for a folder of FITS lights without changing the original files.

- WBPP runs and exported scripts now use the overscan crop and single
  per-frame bias region from the rig settings or frame headers.

- PSF Studio Steps videos show the starting slider positions and values
  on the before picture. The sliders move with the transition to the
  edited picture in both the preview and the exported video.

- In PSF Studio Steps videos, start with the default channel colors or
  your own. Show RGB calibration and background extraction side by side
  with a magnified view of the difference.

- Add a finished picture to a project, as a JPEG, PNG or TIFF file or from PSF
  Studio, and the [Sky](../SKY_COVERAGE.md#show-a-finished-picture) shows it over
  the project's stacks. PSF Guard finds its place from its stars, or you place it
  by hand. (#1408)
- **Save PNG** on the Sky now includes the stacks and finished pictures that the
  map shows. (#1408)
- **PSF Studio › Video › Steps** shows the mask before a masked edit.
  Use **Show mask** to add that view to a saved video. **Star stretch**
  can show the RGB stars alone before and after the stretch. (#1411)

- **Rigs › Live** shows the running rigs first, on larger cards. The other
  rigs follow on smaller cards under **Not running**.
- A rig that is offline is shown in gray instead of red, on **Rigs › Live**
  and on the Sky. The dot on the **Rigs** tab is green while every rig is
  running and gray otherwise, so it no longer turns red when a rig is off.
- With **Live** on, a rig's name on the Sky moves outside the images when you
  zoom in, so it no longer covers its target. The glow around a target you
  point at also keeps its size.
- Zoom in where several stacks overlap on the Sky, and
  [**Stack on top**](../SKY_COVERAGE.md#choose-the-stack-on-top) lists them. Click a stack to draw it
  over the others.
- When a plan gets a rig or a panel that its fused project does not have,
  the plan's **Rigs** tab still offers to add it. Now you can also click
  **Dismiss** to leave it out. The notice returns only for rigs and panels
  you add later. See
  [Fuse a plan's rigs](../STACKING_PREVIEWS.md#fuse-a-plans-rigs).

- The Docker image can run a mounted PixInsight installation with a
  virtual display. PSF Guard limits startup memory use under Xvfb and
  passes absolute paths to PixInsight even when the runs folder is relative.

- Two workers with the same token and name, such as the desktop worker and
  the Windows service on one computer, no longer replace each other many
  times a second. One keeps running, and **Settings › Performance ›
  Workers** warns about the other. You only need to update the server for
  this. (#1437)
- `psf-guard-cli worker-service install` stops the desktop worker that uses
  the same settings and turns off **Start worker at login**. (#1437)

- PSF Studio's continuum subtraction now follows color. Under **Method**,
  **Stars** clears red and blue stars alike from Ha and SII, and **Galaxy**
  clears a galaxy's core and arms together while its H II regions stay. Set
  **Strength %** if too much or too little is subtracted. Pictures you
  already made keep **One scale** until you change **Method**.
  [Subtract continuum from a line](../../studio/README.md#subtract-continuum-from-a-line).
- PSF Guard's **RGB + emission**, **LRGB + emission** and **Narrowband +
  broadband structure** previews can subtract continuum by **Stars** or
  **Galaxy** too: choose it as the **Method** under **Subtract continuum**.
  They can apply a line that **One scale** refuses because its stars differ
  in shape from the broadband ones. A Studio picture that uses them can be
  saved as a Color setup. Your saved previews and setups keep **One scale**.
  [Choose how the continuum is fitted](../STACKING_PREVIEWS.md#choose-how-the-continuum-is-fitted).
