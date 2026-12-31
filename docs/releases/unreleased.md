# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- When a catalog's frames are no longer below its image folders, preview
  generation counts them once instead of failing them again on every
  pass. The **Generating previews** row shows how many files were not
  found, the server log reports the number when it changes, and later
  passes skip those frames until the folder index lists their files. The
  startup log shows the full path of a relative cache, stack or
  calibration folder, such as the default `./cache`.
  ([#1310](https://github.com/theatrus/psf-guard/issues/1310))
- With **Live** on, a rig's label on the Sky no longer covers its target when
  you zoom in. The glow around a target you point at also keeps its size.
