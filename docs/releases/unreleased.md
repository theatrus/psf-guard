# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- PSF Studio: choose how **Open in external editor** writes a picture and which app opens it, under **Settings › External editor**. Write a 16-bit or 32-bit TIFF, an XISF for PixInsight, or a FITS, and open it in PixInsight, Photoshop or another app you choose instead of the file's default app.
- PSF Studio: with more than one Studio window open, turning off **Check for new versions** or clicking **Hide until the next release** now stays saved. Before, a check that finished in another window at the same moment could turn the check back on or show the button again.
- **Night alerts.** PSF Guard can send a message to ntfy, Discord, Slack or
  a webhook when the newest frames of a target all fail screening, when a
  target reaches its goal, or when a night's frames have been stacked, for
  each target or as one summary. Turn them on under **Settings → Exports &
  integrations → Alerts**, and click **Send test** to check a destination.
  Pair a **Chatstronomy** destination with the Chatstronomy Hub, and each
  alert posts in the Discord channels of the telescope that took the frames.
  See [Night alerts](../ALERTS.md).
