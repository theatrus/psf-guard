# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Images and Sequence scroll more smoothly in Safari and the macOS app,
  most of all with simplified cards.
- A folder import, in the app or with `psf-guard import`, now adds WBPP
  master lights it finds as WBPP stacks of their target, for WBPP runs that
  PSF Guard did not start. PSF Guard reads WBPP's log to find which target
  each master's lights belong to, and keeps a copy of the log with the stack
  for download.
