# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Images, Sequence and Stacks show every light in the catalog. Before, they
  stopped at 10,000, so a catalog with more lights left the rest out of
  Images with no project chosen. PSF Guard now reads the lights in pages of
  5,000.
  ([#1290](https://github.com/theatrus/psf-guard/issues/1290))
