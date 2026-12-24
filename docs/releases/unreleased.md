# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- PSF Guard and PSF Studio use Seiza 0.73.3. Stacks and calibration masters
  made before this update are made again the next time they are needed.
  - A wide-field mosaic keeps its lens correction when one panel's first
    frame is poor. Seiza tries that panel's frame with the most stars
    before it gives up on the correction.
  - PSF Studio can fuse stacks that show different parts of one stack's
    field. Each must overlap the stack whose pixels the fused stack is on,
    but not the others.
