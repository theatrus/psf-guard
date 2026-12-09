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
  and opens the stacks as a picture. **Update stacks**, in Setup, adds new
  frames to the picture's stacks and keeps your edits. See
  [Stack light frames into a picture](../../studio/README.md#stack-light-frames-into-a-picture).
- PSF Studio's start page lists the stack files you add before it opens
  them. Each file's row shows the channel Studio read from the file, and
  you can change the channel, how a color camera's stack is split, and
  whether the file holds stars. A stack file with no `FILTER` header and no
  filter in its name can now be opened: choose its channel in the list.
  See
  [Start a picture from stack files](../../studio/README.md#start-a-picture-from-stack-files).
