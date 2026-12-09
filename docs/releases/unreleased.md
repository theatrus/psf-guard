# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Stacks can be drizzled. Under **Settings → Processing → Stacking →
  Stacking method**, **Drizzle** places each frame's pixels on a grid 1 to
  4 times finer than the reference frame's after the final pass, instead
  of resampling them, and **Drop size** sets each pixel's footprint. It
  helps when frames are dithered by several pixels. Turning it on shows
  stacks built without it as out of date, and their rebuild reuses each
  stack's checkpoint. See
  [Stacking method](../STACKING_PREVIEWS.md#stacking-method).
- PSF Studio offers PSF Guard's stacking choices for the pictures it
  stacks from light frames, with the same labels, help and defaults. On
  the start page and in Setup, choose the **Method** preset, each single
  choice, a **Drizzle**, and **Frame selection**, which leaves out lights
  with few or faint stars, or with elongated or spread-out stars, compared
  with the filter's other lights. Setup lists each light left out and why.
  In Setup, a change applies at the next **Update stacks**. See
  [Choose how a picture is stacked](../../studio/README.md#choose-how-a-picture-is-stacked).
- The stacking choices take less room. In both apps, **Method details**
  holds the single choices of the method, collapsed under a line that
  shows them, while a preset holds. In PSF Studio, **Selection limits**
  does the same for frame selection's limits while a level holds. A
  section is open while its choices are custom, and each app keeps it
  as you last left it.
- A stack no longer takes a light with no stars as its reference frame.
  When some of a target's lights were taken through cloud or behind an
  obstruction, PSF Guard and PSF Studio could build the stack on one of
  them, and then nearly every other light failed registration. The
  reference frame now comes from the lights with the most stars. PSF Guard
  builds each stack and color preview again once after this update,
  because the reference frame may change; a stack whose reference frame
  stays the same comes out the same. See
  [Stacking method](../STACKING_PREVIEWS.md#stacking-method).
- Both apps link to Seiza from **Settings**. In Studio, **About PSF Studio**
  also lists the author and open-source licenses.
  On phones, the PSF Guard Settings header leaves more room for the controls below.
- PSF Studio turns a picture by 90° without cropping it. Click **Turn 90°
  left** or **Turn 90° right** in the top bar; click twice for 180°.
  Exports show the turned picture, and Undo turns it back. See
  [Turn a picture by 90°](../../studio/README.md#turn-a-picture-by-90).
- PSF Studio stacks light frames itself. On the start page, add the
  folders with a target's lights and calibration frames. Studio sorts the
  frames by their headers and shows each filter's lights and how many of
  them have matching bias frames, darks and flats. You choose the target,
  the filters to stack and the calibration, and Studio stacks each filter
  and opens the stacks as a picture. Setup keeps the record of how each
  stack was built, tells you when the folders have new or changed frames,
  and lets you add and remove folders. **Update stacks** adds new frames
  to the picture's stacks and keeps your edits, and **Stack everything
  again** builds every stack from every frame. An exported workspace file
  brings the stacks, the folders and the record, and no light frames. See
  [Stack light frames into a picture](../../studio/README.md#stack-light-frames-into-a-picture).
- PSF Studio's start page lists the stack files you add before it opens
  them. Each file's row shows the channel Studio read from the file, and
  you can change the channel, how a color camera's stack is split, and
  whether the file holds stars. A stack file with no `FILTER` header and no
  filter in its name can now be opened: choose its channel in the list.
  See
  [Start a picture from stack files](../../studio/README.md#start-a-picture-from-stack-files).
- PSF Studio stacks a mosaic from light frames. When the folders have
  several targets, choose **Mosaic** beside **Picture of** and click the
  targets that are its panels. Studio stacks each filter's lights of every
  panel onto one canvas. See
  [Stack a mosaic](../../studio/README.md#stack-a-mosaic).
- Picture setup in PSF Studio lists the stacks a picture got from a PSF
  Guard server and shows whether the server has built them again since.
  **Update stacks** downloads the changed stacks and keeps your edits, and
  **Opened from** switches between the stacks PSF Guard made and the
  stacks WBPP made. See
  [Update a picture's stacks from the server](../../studio/README.md#update-a-pictures-stacks-from-the-server).
- PSF Studio's start page warns when the star catalog, the blind index or
  Gaia photometry is not installed, and opens Settings to install them. A
  picture whose first stack could not be plate solved shows the reason
  with **Colors not calibrated**.
- While PSF Studio stacks light frames into a new picture, a page shows the
  run's steps and a row for each filter with what the run is doing to its
  stack. When a run does not finish, the page shows the reason, and you can
  go back to your choices or stack again.
- The list of an assistant's edits in PSF Studio also shows when the
  assistant stacks light frames, updates a picture's stacks or changes its
  stack files. The list stays in view over Setup, the start page and the
  page of a stacking run.
- PSF Studio has one button for adding files to an open picture: **Add
  input from a file…**. The picture's files are listed under **Stack
  files** in Setup, where you choose what each one holds: a stack, the
  stars of a stack, or a stack made on a comet. You can change that for a
  stack after you added it. This replaces **Add stars from a file…**. See
  [Add stack files to an open picture](../../studio/README.md#add-stack-files-to-an-open-picture).

- PSF Studio opens a comet picture from files. Open each channel's stack
  made on the stars with its stack made on the comet. For a comet stack
  from PixInsight's CometAlignment, choose **A comet stack** in the file's
  row.
  PSF Studio finds the nucleus of a comet stack whose headers do not record
  the comet.
- PSF Studio subtracts continuum from line stacks opened from files, such
  as WBPP masters. It reads where each stack saturates from its headers or
  its full scale. To set a level yourself, use the new **Saturation level**
  field.
- When a stack has no clipping map, PSF Studio measures which of its stars
  saturated and leaves them out of the continuum fit. The stars appear
  under **Masks** as **Saturated stars of R**, for example, where you can
  paint stars in or out.
- **Simplified cards.** Images, Sequence and mosaic cards can show more of the image. A simplified card hides its score, chips, overlays and status line, draws a thinner border, and shows its grade as a dot before the filter. By default only cards narrower than 240 pixels are simplified. Images and Sequence each choose small cards, small and medium cards (narrower than 400 pixels), all cards or none: use **Simplify** in the View panel or **Simplify cards in Images** and **Simplify cards in Sequence** in Settings › Review. See [Simplified cards](../SCREENING.md#simplified-cards).
- **Steadier scrolling in Images and Sequence.** Cards not yet drawn now hold almost exactly the room they will take, so rows move by a few pixels at most as they scroll into view, instead of tens.
