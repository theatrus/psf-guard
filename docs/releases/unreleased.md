# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- A locked panel in a plan's framing shows the angle its target is planned
  at beside the angle its frames were shot at. When they differ by more
  than a degree, **Plan at the shot angle** sets the target to the shot
  angle at the next activation. The frames stay with the target, and
  Sequence stops grading them as **Rotation off plan**.
  ([#1302](https://github.com/theatrus/psf-guard/issues/1302))
- Night forecasts can use each rig's own step times. Under **Settings →
  Rig setup › Limits and delivery › Forecast timings**, set the download
  time per exposure, the dither, target change and filter change times, and
  an autofocus run with its interval; set them for every rig or a site in
  observing preferences. Forecasts and hours owed use them in place of the
  fixed 15 s per exposure, and the night's panel lists the times used.
  ([#1304](https://github.com/theatrus/psf-guard/issues/1304))
- Each filter can dither at its own interval under Director. Set **Dither
  every** on a template in **Settings → Presets → Exposure templates**, or
  on a rig's own template; leave it blank to use the project's or the
  Director Session's interval, or enter 0 to turn dithering off for the
  filter. While the Director Session dithers, each exposure uses its
  template's interval. Before, Director used the session's interval for
  every filter. Night forecasts now count dithers for each filter
  separately, as the plugin does.
  ([#1301](https://github.com/theatrus/psf-guard/issues/1301))
- You can set Target Scheduler's **Flats handling** once for every project
  on a rig, a site or all rigs, beside the other scheduling defaults. In
  **Settings › Rig setup › Limits and delivery**, set it, save, and click
  **Apply** to write it into every project in the rig's database, including
  projects with no frames yet. Projects PSF Guard creates take the value too.
  The choices now match Target Scheduler's: **Within 10 days** and
  **Within 14 days** are offered, and a project's own editor lists cadences
  in days, not sessions. An MCP client with write access can now save these
  defaults with `save_preferences`.
  ([#1305](https://github.com/theatrus/psf-guard/issues/1305))
- **Rigs › Live** lists a problem when a rig's Sync plugin sends captures
  but has not pulled planning for three days, when a Director rig calls in
  but has not pulled its program for six hours, and when a plugin is paired
  twice or not at all. **Open Rig setup** goes to the pairings, where you
  can remove a stale one. **History** shows when the Sync plugin last pulled
  planning and grades. The MCP server's `get_live` returns the same, and
  `remove_pairing` removes a stale pairing.
  ([#1308](https://github.com/theatrus/psf-guard/issues/1308),
  [#1309](https://github.com/theatrus/psf-guard/issues/1309))
- **Rigs › Live** shows each rig as a card with the newest light in its
  database. Click the preview to open the light in **Images**. Each card
  also shows what the rig is doing, the light's guiding RMS, camera
  temperature, star count and HFR, a chart of HFR and guiding over the
  night, and the rig's problems. A new light appears within a minute of the
  server receiving it. Click **Table** to see the rigs as rows, as before.
  ([#1320](https://github.com/theatrus/psf-guard/issues/1320))
- In Settings, a rig's pages, **Sites** and **Exposure templates** use the
  full width of Settings, which stays centered on a wide screen. Before, they
  sat in a narrow column at the left. When the rig's page is narrow, **Rig
  setup** lists its sections in a row of tabs above the section, so the
  **Target Scheduler templates** table shows every column on a laptop
  screen. In a narrower window the table scrolls sideways in its own box.
  ([#1300](https://github.com/theatrus/psf-guard/issues/1300))
- A project's Target Scheduler settings include **Smart exposure order**,
  which you can turn on or off there. The MCP server's
  `get_project_scheduler` and `list_projects` tools, and the matching API
  routes, return `smart_exposure_order`; `list_projects` also returns
  `flats_handling`. `update_project` now refuses a setting it does not know,
  and its message shows the field name, so a misspelt setting no longer
  answers `updated` while changing nothing.
  ([#1306](https://github.com/theatrus/psf-guard/issues/1306))
- The MCP server's `list_projects` tool and the API's
  `GET /api/db/{db}/projects` and `/projects/overview` now list every
  project, including active projects with no frames yet. Before, they left
  those projects out, though rig scheduling counted them. Add
  `with_frames=true` to list only projects with captured frames, as PSF
  Guard's own pages still do. A project page in Planning that cannot be
  planned no longer says a project with no frames is missing from the
  catalog. ([#1307](https://github.com/theatrus/psf-guard/issues/1307))
- Images, Sequence and Stacks show every light in the catalog. Before, they
  stopped at 10,000, so a catalog with more lights left the rest out of
  Images with no project chosen. PSF Guard now reads the lights in pages of
  5,000. When Images shows more than 2,000 cards, it draws only the cards
  near the part of the page you can see, so a catalog of 20,000 lights
  scrolls without the browser running short of memory.
  ([#1290](https://github.com/theatrus/psf-guard/issues/1290))
- **Settings › Databases** can fix every target's stored position at once.
  Click **Check target positions** to list the targets stored away from
  where their frames' plate solves agree, then click **Move *N* targets**
  to move them all. Each target keeps its frames, grades and exposure
  plans, and frames rejected as off target return to Pending when their
  own plate solve agrees. Before, you opened a frame of each target and
  clicked **Fix target position** one at a time. See
  [Fix every target's position at once](../ASTROMETRY_QUALITY.md#fix-every-targets-position-at-once).
  ([#1219](https://github.com/theatrus/psf-guard/issues/1219))
- The calibration guide explains what a dark's noise and hot pixels are
  compared with: the median of its peers without stray light, which can
  come from other nights. A dark whose noise looks close to the frame
  panel's Session column can still be graded noisy. See
  [What is judged](../CALIBRATION_LIBRARY.md#what-is-judged).
  ([#1288](https://github.com/theatrus/psf-guard/issues/1288))
