# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- **Night alerts: tonight's plan.** PSF Guard can send each rig's plan for
  the night before dusk at its site: when the sky is dark, the Moon, and each
  target with its times, filters and frames. Turn on **Tonight's plan** under
  **Settings → Exports & integrations → Alerts** and set **Minutes before
  dusk**. This needs Director. See
  [Tonight's plan](../ALERTS.md#tonights-plan).
- **Catalog color** in PSF Studio gives stars taken from one channel, such
  as H-alpha, the colors the Gaia catalog measured for them. Select the
  stars layer, set its color to white, and raise **Catalog color**: red
  stars turn orange and hot stars blue, as they are in an RGB picture. Stars
  fainter than the catalog lists take the typical color of the field.
  **Changes** chooses whether each star keeps its brightness (**Hue**) or a
  red or blue star turns darker (**Hue and brightness**). Catalog color
  needs the Gaia photometry catalog and a plate solve, which **Run tools**
  makes.
- **Stars from another program in PSF Studio.** When you removed stars
  with StarXTerminator, StarNet or another program, open the starless stack
  together with its stars file, named like `M42_Ha_stars.fits`. PSF Studio
  lists the stars under **Stars and lines** and draws them on their own
  layer, and Star stretch, Star reduction and the tools work on them as on
  the stars of Studio's own star removal. **Add stars from a file…** in
  **Inputs** adds stars to a picture already open. See
  [Use stars removed in another program](../../studio/README.md#use-stars-removed-in-another-program).
- **Saving storage settings on Windows.** Saving **Settings → Storage &
  backups → Folders & limits** or **Settings → Exports & integrations →
  PixInsight** no longer fails now and then with "Access is denied". The
  save failed when the WBPP storage cleanup read its list of run folders at
  the same moment.
