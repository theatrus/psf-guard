# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Windows Setup explains that it installs PSF Guard and PSF Studio. Select
  **Open PSF Studio** on the last page to start Studio when setup finishes.
  **Create desktop shortcuts for both apps** adds a shortcut for each app.

- PSF Studio shows the edits an assistant makes through the MCP server in a
  list over the canvas as they arrive, and **History** marks each of them
  **MCP**, so you can tell them from your own. Click **Hide** to close the
  list; **Show MCP edits** under **History** opens it again.
- PSF Studio measures the brightest highlights at full resolution for layered
  HDR stretches. Bright stars and comet nuclei keep their detail even when
  the surrounding glow compresses differently. Studio reuses the measurement
  while you adjust the display curve. Studio draws the picture while it
  measures and redraws when the measurement is ready. A single hot pixel on
  plain sky no longer sets the white of a layered HDR stretch.

- PSF Studio no longer fails a NoiseXTerminator step with "Conflicting denoise
  options" when more than one of its Denoise settings is set. Each of the
  tool's bands takes the narrowest setting you set for it.
- PSF Studio.app for macOS now includes ONNX Runtime, so the **Seiza noise
  model** and **Seiza sharpen model** tools are offered once their models are
  installed. The app could not load the ONNX Runtime that Settings
  downloads, and left both tools out of the Tool menu without saying why. A
  tool that cannot run on this computer now shows its reason under the menu.
- The PSF Guard desktop app for a Mac with Apple silicon runs Seiza's noise
  and sharpen models on the ONNX Runtime inside the app. The app could not
  load the ONNX Runtime that Settings downloads. **Settings › Processing ›
  Processing tools** and the worker's settings now show **Inside the PSF
  Guard app** and offer only the model downloads there.
- **Comets.** Each channel of a comet target now builds a stack made on the
  comet beside the usual one made on the stars, following the comet's orbit
  from Seiza's minor-body catalog. A target named for a comet is one; on the
  Stacks page you can choose another comet or mark a target as not one. RGB
  and LRGB color pictures of a comet join the two stacks, with sharp stars
  and a sharp comet; this needs StarXTerminator. See
  [Comets](../STACKING_PREVIEWS.md#comets). A Director plan can follow a
  comet too: choose it in the target search, and rigs run by the Director
  plugin follow it each time they slew. Choose which way the tail points
  or set the nucleus offsets and camera angle by hand. Director checks
  the moving comet against horizon, altitude, meridian and Moon limits
  throughout each exposure. Feasibility
  follows the camera framing through the night, and activation warns when an exposure is
  long enough for the nucleus to streak. See
  [Follow a comet](../DIRECTOR.md#follow-a-comet). PSF Studio opens a
  comet target's comet stacks beside its star stacks and starts with the
  **Comet over its stars** recipe: the comet without its stars, under the
  star stacks' stars. The comet's stretch reaches its brightest head, so the
  coma keeps its gradient to the nucleus. The comet takes the colors that
  color calibration measured on the star stacks, so its sky is neutral. The
  stars are masked along the trails the comet left in the star stacks. The
  comet stacks are named **R comet**, **G comet** and **B comet**, apart
  from the star stacks **R**, **G** and **B**. See
  [Process a comet](../../studio/README.md#process-a-comet).
- **Comets through MCP.** An agent connected to PSF Guard's MCP server can
  make a catalog from a folder of comet frames, mark the comet, build the
  stacks made on the comet and on the stars, and compose the color picture
  that joins them. See
  [Build a comet from its frames](../MCP.md#build-a-comet-from-its-frames).
- **PSF Studio: rename a stack.** Select a stack's row in the tree, such as
  **R comet**, and click its name under **Name** to give it your own name. The tree, its layers
  and the steps that use it show the new name. See
  [Rename a stack](../../studio/README.md#rename-a-stack).
- **PSF Studio: bright detail above a stretch's white point.** In an HDR
  picture, star cores and other detail brighter than a stretch's white point
  keep their gradient. Before, a steep stretch drew all of it at the
  brightest value. In SDR, the **White point** of a GHS, Linear or Asinh
  first stretch can go above 1, up to the input's brightest sample.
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
- **MCP: night plans and Live.** An agent connected to PSF Guard can now mark nights available, unavailable or limited to some hours, override what a Director rig shoots on one night, change a Target Scheduler rig's project priority and state and which targets are active, and read or refresh a site's forecast. `get_night_plans` can plan with unsaved changes and list a night's candidates and scores. `get_live` returns what **Rigs › Live** shows, and `get_plugin_history` lists the plugins' recent actions. See [Plan and follow a night](../MCP.md#plan-and-follow-a-night).
- **PSF Studio: HDR and wide color on Windows.** On a Windows display in HDR
  mode, the canvas now shows an HDR picture's highlights brighter than
  white, and uses Display P3's colors when the display shows them. Before,
  the Windows canvas was SDR sRGB on every display. Turn on **Use HDR** in
  Windows Settings › System › Display. This needs a GPU with DirectX 12;
  without one the canvas stays SDR. The x64 Windows app includes the shader
  compiler it uses to open the HDR canvas faster. See
  [HDR and wide color on Windows](../../studio/README.md#hdr-and-wide-color-on-windows).
