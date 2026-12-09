# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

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
- PSF Studio opens a comet picture from files. Open each channel's stack
  made on the stars with its stack made on the comet, or add a comet stack
  from PixInsight's CometAlignment with **Add comet stack from a file…**.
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
