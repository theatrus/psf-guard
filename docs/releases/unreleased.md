# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Color calibration can measure against Gaia DR4, in PSF Guard's previews
  and in PSF Studio. With a Gaia DR4 sky cell or `gaia-dr4.bin` in the
  catalogs folder, calibration uses stars to G 17 in place of G 13, which
  gives a picture with a narrow field several times as many stars to
  measure. Gaia colors is still used for a picture the DR4 files do not
  cover. The calibration line shows `Gaia DR4 stars` when DR4 was used.
  DR4 stars are measured where they were on the date the picture was
  taken, so stars that move quickly across the sky still match.
  To install the sky cell a picture lies in, click **Check Gaia DR4** on a
  preview card's calibration line or on PSF Studio's Color calibration
  step, then **Download Gaia DR4**; the button shows the size first. See
  [Calibrate against Gaia DR4](../STACKING_PREVIEWS.md#calibrate-against-gaia-dr4).
  After this update PSF Guard composes each color preview again the first
  time it is opened.
- Images and Sequence scroll more smoothly in Safari and the macOS app,
  most of all with simplified cards.
- A folder import, in the app or with `psf-guard import`, now adds WBPP
  master lights it finds as WBPP stacks of their target, for WBPP runs that
  PSF Guard did not start. PSF Guard reads WBPP's log to find which target
  each master's lights belong to, and keeps a copy of the log with the stack
  for download.
- A mosaic PSF Studio stacks from light frames is laid out around the
  panel nearest its middle, not the first panel by name, so the panels at
  the edges are stretched less. Studio chooses the panel from the lights'
  `RA` and `DEC` headers, for a mosaic of three or more panels, and Picture
  setup shows which panel it chose. A mosaic you already stacked keeps its
  layout. See [Stack a mosaic](../../studio/README.md#stack-a-mosaic).
- PSF Studio stacks one target's lights from several telescopes or cameras
  into one picture. For a filter with lights from more than one telescope,
  Studio stacks each telescope's lights on their own, then fuses the
  stacks: each counts by how sharp and how clean it is. Fusing needs the
  star catalog. To stack all of a filter's lights as one stack, as before,
  choose **Stack together** under **Lights from several telescopes**. See
  [Stack lights from several telescopes](../../studio/README.md#stack-lights-from-several-telescopes).
- PSF Studio opens a picture from two or more stack files of one channel,
  such as an H-alpha stack from each of two telescopes. Until now it asked
  you to remove one. Studio fuses the channel's stacks into one stack, each
  counting by how sharp and how clean it is, and Picture setup shows each
  file's share. You can also add a second stack to a channel of an open
  picture. Fusing needs the star catalog. See
  [Fuse several stacks of one channel](../../studio/README.md#fuse-several-stacks-of-one-channel).
- PSF Studio stacks folders that hold stacked images and no light frames,
  so a mosaic whose panels are already stacked can be joined into one
  picture. Until now it found no light frames in such folders. Studio
  stacks the stacked images as they are, with no calibration frames, and
  tells panels that share an `OBJECT` header apart by where they point.
  Folders with light frames are stacked from the light frames as before,
  and the start page shows how many stacked images it left out. See
  [Stack a mosaic from stacked panels](../../studio/README.md#stack-a-mosaic-from-stacked-panels).
