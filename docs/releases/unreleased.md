# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- **Catalog color** in PSF Studio gives stars taken from one channel, such
  as H-alpha, the colors the Gaia catalog measured for them. Select the
  stars layer, set its color to white, and raise **Catalog color**: red
  stars turn orange and hot stars blue, as they are in an RGB picture. Stars
  fainter than the catalog lists take the typical color of the field. It
  needs the Gaia photometry catalog and a plate solve, which **Run tools**
  makes.
