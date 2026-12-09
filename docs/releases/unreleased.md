# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- PSF Studio turns a picture by 90° without cropping it. Click **Turn 90°
  left** or **Turn 90° right** in the top bar; click twice for 180°.
  Exports show the turned picture, and Undo turns it back. See
  [Turn a picture by 90°](../../studio/README.md#turn-a-picture-by-90).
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
- **Simplified cards.** Images, Sequence and mosaic cards can show more of the image. A simplified card hides its score, chips, overlays and status line, draws a thinner border, and shows its grade as a dot before the filter. By default only cards narrower than 240 pixels are simplified. Images and Sequence each choose small cards, small and medium cards (narrower than 400 pixels), all cards or none: use **Simplify** in the View panel or **Simplify cards in Images** and **Simplify cards in Sequence** in Settings › Review. See [Simplified cards](../SCREENING.md#simplified-cards).
- **Steadier scrolling in Images and Sequence.** Cards not yet drawn now hold almost exactly the room they will take, so rows move by a few pixels at most as they scroll into view, instead of tens.
