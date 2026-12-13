# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- A folder import places a new target where N.I.N.A. recorded the object
  being imaged (`OBJCTRA` and `OBJCTDEC`), not where the mount reported it
  was pointing (`RA` and `DEC`). A mount centered by offset rather than
  synced, as on many hosted rigs, can report a position a degree or more
  away, which made astrometry grading mark frames that were on target as
  off target. To correct a target imported before this update, open one of
  its frames and click **Fix target position** in **Sky context**. PSF Guard
  moves the target to where its solved frames point and returns frames
  rejected as off target to Pending. See
  [Fix a target stored in the wrong place](../ASTROMETRY_QUALITY.md#fix-a-target-stored-in-the-wrong-place).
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
