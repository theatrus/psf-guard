# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Stacks can be drizzled. Under **Settings → Processing → Stacking →
  Stacking method**, **Drizzle** places each frame's pixels on a grid 1 to
  4 times finer than the reference frame's after the final pass, instead
  of resampling them, and **Drop size** sets each pixel's footprint. It
  helps when frames are dithered by several pixels. Mosaics are drizzled
  too, keeping their matched panel backgrounds and blended seams. Turning
  it on shows stacks built without it as out of date, and their rebuild
  reuses each stack's checkpoint. See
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
