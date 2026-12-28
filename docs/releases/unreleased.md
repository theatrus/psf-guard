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
- PSF Studio places every filter of a picture from several telescopes on the
  same pixels. You can combine H-alpha from one telescope with OIII from
  another when their pixel scales differ; before, Studio could not line them up
  when the scales differed by more than 8%.
- Under **Sky in the picture**, choose **All the sky covered** to keep the sky
  of every telescope. **One telescope's frame** is the default and covers the
  frame of the telescope with the finest pixels, as before. Pictures you already
  made keep their frame. See
  [Choose the sky in the picture](../../studio/README.md#choose-the-sky-in-the-picture).
- PSF Studio fuses mosaics from several telescopes. It stacks each telescope's
  panels into a mosaic of its own, then fuses the mosaics, so the telescopes
  can have different cameras and pixel scales, and can divide the panels
  between them. A stack counts for more in the panels where it has more frames.
  When you next update the stacks of such a mosaic, Studio stacks it this way;
  choose **Stack together** to keep one stack for all of its lights. See
  [Mosaics from several telescopes](../../studio/README.md#mosaics-from-several-telescopes).
- PSF Guard fuses lights from several telescopes too. When a target's lights
  in one database are from more than one telescope or camera, each telescope's
  lights are stacked on their own and the stacks are fused, one for each
  filter, mosaics included. The card shows what each telescope adds and offers
  its own stack as a FITS file. PSF Guard stacks such targets again the next
  time you build or refresh them. This needs the star catalog. To keep one
  stack for all of the lights, choose **Stack together** under **Settings ›
  Processing › Stacking › Several telescopes**. See
  [Lights from several telescopes](../STACKING_PREVIEWS.md#lights-from-several-telescopes).
- A **fused project** combines projects of several rigs, each in its own
  database, into one stack for each filter, mosaics included. Open a project's
  Stacks page and click **Fuse with other rigs**; PSF Guard suggests the
  projects that show the same sky and matches their targets for you to check.
  The rigs' databases do not change. Each fused stack shows the share, frames,
  exposure and nights of every rig, with links to that rig's stacks and
  lights, and each rig's project and frames link back. PSF Guard composes color
  previews from the fused stacks, and PSF Studio opens them from the server's
  **Fused projects** and saves pictures to the server. See
  [Fuse projects of several rigs](../STACKING_PREVIEWS.md#fuse-projects-of-several-rigs).
- Fused projects are now part of your plans and the Library. When several rigs
  shoot a plan, click **Fuse these rigs…** on its **Rigs** tab. If the plan
  later gets a rig or a panel that the fused project does not have, the tab
  shows what is missing and a button to add it; click **Dismiss** to leave it
  out. Framing can show the fused stacks under **Stack shown**, a fused
  project's rows in the Library link to it, and the project picker lists fused
  projects. See
  [Fuse a plan's rigs](../STACKING_PREVIEWS.md#fuse-a-plans-rigs).
- The FITS header of a fused stack lists the name, telescope, camera, frames,
  exposure and share of each stack it was made from, as far as they are known.
- When you apply processing to a stack just as PSF Guard starts to repeat the
  old settings on it, PSF Guard now always stops its own run. Sometimes that
  run stayed in the line and used the tools for a result nobody would see.
