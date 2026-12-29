# MCP server for agents

A running PSF Guard server is also a Model Context Protocol (MCP) server.
An agent such as Claude Code can list catalogs, read grades and quality
evidence, score sequences, apply grades, and start imports, quality scans
and WBPP runs through it. The endpoint is `/api/mcp` on the same port as
the UI. It uses the streamable HTTP transport, stateless, with JSON
answers, so a reverse proxy needs nothing extra.

## Connect

On a server with user accounts, open **Settings › Server & access › Users › API tokens** and
choose **Connect an agent**. It mints a token of your own (read only unless
you tick **Let it grade and start jobs**) and shows the setup to paste for
Claude Code and for Codex, with this server's URL. **+ New token** mints one
with a label, expiry or user of your choosing, and shows the same setup.
From the CLI:

```bash
psf-guard users token create editor --label "claude on laptop" --expires-days 90
```

The token is shown once. Send it as a bearer credential.

For Claude Code:

```bash
claude mcp add --transport http psf-guard https://guard.example/api/mcp \
  --header "Authorization: Bearer psfg_…"
```

For Codex, add the server to `~/.codex/config.toml` and give it the token
through an environment variable, so the token never sits in the file:

```toml
[mcp_servers.psf-guard]
url = "https://guard.example/api/mcp"
bearer_token_env_var = "PSF_GUARD_TOKEN"
```

```bash
export PSF_GUARD_TOKEN=psfg_…
```

Any MCP client that speaks streamable HTTP works the same way: URL
`https://guard.example/api/mcp`, header `Authorization: Bearer psfg_…`. The
URL must end in `/api/mcp`.

A loopback server with no accounts, which is what the desktop app and
`psf-guard server` on a developer machine run, needs no token. Its
**Settings › Server & access › Agents (MCP)** page shows the setup:

```bash
claude mcp add --transport http psf-guard http://127.0.0.1:3000/api/mcp
```

In the desktop app, choose **Settings › Server & access › Server › Fixed port**, save it, and
restart the server to keep this URL across restarts. This sets the port for
the whole desktop HTTP server, including browser access and every API, as
well as MCP. **Agents (MCP)** links to the same Server controls. If the port is in
use on a later start, the app reports the conflict and lets you change it
instead of choosing another port. The CLI server already supports `--port`
and `[server].port` in its TOML configuration.

A network server with no accounts returns HTTP 401 here as it does everywhere
else. See [server authentication](AUTHENTICATION.md).

## What a token may do

A token acts as its user. An editor's token can grade and start jobs; a
viewer's token, or any token minted **read only**, can only read. Every tool
sends its request back through the same `/api` router the UI uses, as the
caller, so the read-only role, `--allow-database-management` and each
handler's own checks apply to an agent exactly as to a person. A refusal
comes back as a tool error with the API's own message, so an agent can
explain it.

A token cannot mint or revoke tokens. That takes a browser session.

## Tools

Catalog tools take `database`, the id (slug) or name from
`list_databases`; Planning tools take a `plan_id` from `list_plans` or a
`rig` from `list_rigs`. Results are JSON text, the same shapes the UI API
returns. When no tool fits, `api_routes` lists every route `api_get` can
read, below `/api`, as you.

| Tool | What it answers | Needs write |
|---|---|---|
| `list_databases` | Open catalogs: id, name, path, image folders | |
| `list_projects` | Projects with targets, plans, progress, recent frames | |
| `list_targets` | Targets with coordinates, grade counts, last capture | |
| `query_fields` | List the available light frame fields, types, units, sources and aliases | |
| `list_images` | [Select lights](QUERY.md) with `scope`, `where` and `sort`, or filter by project, target, grade and filter name. Choose `metadata_keys` and page with `limit` and `offset`. | |
| `get_image` | One image: grade, location, header metadata, metrics | |
| `get_image_quality` | Score, issues, and place in the sequence, from stored evidence | |
| `analyze_sequence` | Relative scores and suggested rejects for a target, project, or the database | |
| `get_statistics` | Whole-database counts | |
| `get_calibration_report` | Calibration frames the library matches to a project's nights; rejected lights are left out unless `include_rejected` is set | |
| `list_stacks` | A project's latest stack per channel: frames integrated and left out, exposure, the masters each calibration session applied, the SNR outlook, and the `job_id` and `group_index` the other stack tools take. A stack made on a comet has `on_the_comet`: the comet, how fast it moved and how closely the frames' nuclei lined up | |
| `get_stack` | One stack channel frame by frame: sensor temperature, disposition and reason, registration shift and rotation, weight, noise, normalization; and per night, whether the frames were dithered or walked one way | |
| `get_stack_image` | The stack's preview as an image: as the app shows it, or with the background stretched hard (`stretch: "background"`); crop by fractions of the frame, up to 2048 px | |
| `get_stack_calibration` | The masters a stack applied, per session: frames each was built from, with their sensor temperatures and nights, outlier rejection, the lights it calibrated | |
| `explain_calibration` | Why one light got, or missed, each master: for bias, dark, dark flat and flat, every frame the library holds for its camera by night, with sensor temperatures, used, matching but unused, refused with the readings that disagree, or taken though graded suspect; what each master would span; and the light's calibration health findings, each naming the kinds it is about. For flats with measured grouping, the family and how it was chosen (alike range included), the side of a change the flats came from, and a person's choices and the options for one. `kinds` keeps only some kinds, such as `["flat"]` | |
| `get_flat_groups` | Each rig's flat groups: limits, angle term, the rig's clock; per family its groups by night with each session's `response_key`, the splits and joins between groups with why and their dust (every mark counted by kind and shape, the deepest three named), a person's split or join and whether the measurements agree; change events, unmeasured sessions, orphaned choices. Narrow by `project_id` or `rig`; `full` returns the route's answer, with the outlines of each change's deepest 12 marks | |
| `get_flat_group_use` | What each flat group feeds: its flat masters, and the lights that take it by how their flats were chosen and by project | |
| `get_calibration_project_scope` | What one project's lights use from the library: sessions, masters, rigs, headers still being read | |
| `list_calibration_sessions`, `list_calibration_frames` | The library a page at a time, narrowed by project, rig, kind, filter, session, flat group, grade, kept out or nights | |
| `get_calibration_frame` | One frame: grade, findings, measurements beside its session's, and for a flat its spots and large dust, its session's dust and which of it this flat shows | |
| `get_light_flat_options` | The changes some lights were shot during, with each change's key and the sides already chosen | yes, as in the app |
| `get_calibration_duplicates` | The duplicate check or repair, and its plan a page at a time, with the plan's `token` | |
| `get_sky_coverage` | Every target's footprint and exposure by filter | |
| `get_jobs` | One database's jobs: import, quality backfill and scan, WBPP, calibration grading, flat measuring, frame sites, the duplicate check or repair, and reject removal, each with what it waits for, and the jobs that are paused | |
| `get_reject_removal` | The reject removal job: what it does and how far, the latest preview with its `digest`, and the last outcome | |
| `astrobin_csv` | The AstroBin acquisition CSV for a project or target | |
| `grade_images` | Set `accepted`, `rejected` or `pending` with a reason; returns the grades it replaced | yes |
| `start_quality_backfill` | Start the background quality scan | yes |
| `start_import` | Scan the configured folders for new lights and calibration frames, or the folders in `image_dirs` | yes |
| `create_database` | Make a new catalog from folders of frames on the server and import them: projects, targets and exposure plans come from the headers | yes, plus management |
| `get_target_comet`, `set_target_comet` | Whether a target is a comet, and which; mark it as a comet, as not one, or let its name decide | `set_target_comet`: yes |
| `start_color_picture` | Compose a target's RGB or LRGB picture from its latest stacks with the default Color setup; for a comet, join each channel's comet and star stacks | yes |
| `get_color_picture`, `get_color_picture_image` | A color picture's job and progress; its preview as an image, cropped and sized | |
| `start_wbpp_run` | Run PixInsight WBPP on a project's or target's accepted lights | yes |
| `cancel_wbpp_run` | Stop the running WBPP run | yes |
| `get_project_scheduler` | A project's Target Scheduler settings, targets and exposure plans | |
| `get_calibration_library` | Calibration totals: frames and masters, and per rig the count of each kind and the oldest and newest capture | |
| `get_activity` | Stack builds, scheduled refreshes waiting, and WBPP runs across databases; the backup under way and the last one, when you may read backups | |
| `get_backups` | The backup schedule, the archives (no download paths), the run under way and the last one | yes, plus management |
| `list_plans` | Planning: every plan with its target, rigs, goals and state | |
| `get_plan` | One plan: framing, rigs, exposures per band | |
| `get_plan_progress` | Frames per rig and objective against the goals | |
| `get_framing` | The framing draft: center, rotation, mosaic panels | |
| `get_activation` | What was last written to the rigs, and whether the plan changed since | |
| `list_rigs` | Rig profiles and live status | |
| `get_rig_preferences` | A rig's effective observing preferences, and where each value comes from | |
| `get_rig_scheduling` | The Target Scheduler limits a rig would write to each project | |
| `list_templates` | The exposure template library, or a rig catalog's templates | |
| `search_sky` | Find a target by name or designation | |
| `api_routes` | Every route `api_get` can read, with what it answers | |
| `api_get` | Read any of those routes, as you | |
| `create_plan`, `rename_plan` | Start a plan, or rename one at the revision you read | yes |
| `save_plan`, `save_framing` | Save the whole plan or framing object, changed, at the revision you read | yes |
| `take_plan_from_target_scheduler` | Take a plan's values from what a rig's Target Scheduler database holds | yes |
| `check_feasibility` | When the target is observable from each rig's site over the coming nights | yes |
| `get_night_plans` | Each rig's nights: dark and clear hours by marks and forecast, the Moon, the work that fits, and with `schedule`, what each rig's runtime would shoot when. `explain` lists one night's candidates and scores; `override_draft` and `ts_draft` plan with unsaved changes; `refresh` computes the plans again. Kept current by the server | |
| `get_night_marks` | A site's or a rig's marks over a range of nights: available, unavailable or limited to some hours, with notes and the `revision` a change needs | |
| `save_night_marks`, `clear_night_marks` | Mark up to 62 nights, or return nights to the default, at the revision you read | yes |
| `get_night_overrides` | A Director rig's overrides for one night, or the nights in a range that have overrides | |
| `save_night_overrides`, `clear_night_overrides` | Pin, exclude, hold or order what a Director rig shoots on one night, or remove the night's overrides, at the revision you read | yes |
| `save_target_scheduler_changes` | Change a Target Scheduler rig's project priority and state and which targets are active; each row carries the values you read | yes |
| `get_site_forecast` | A site's forecast settings, stored hours, whether night plans use it now, and when the next refresh is due | |
| `refresh_site_forecast` | Request a site's forecast from its provider now | yes |
| `get_live` | What **Rigs › Live** shows: each rig's connection, what it reports doing, its plugins' last contacts and problems, when its Sync plugin last pulled planning and grades, what keeps changes from reaching it (`reach`), and tonight's clear hours and schedule | |
| `get_plugin_history` | The Sync and Director plugins' recent actions on one rig's database, newest first | |
| `remove_pairing` | Remove one pairing of a rig's Sync or Director plugin, such as a stale one a `duplicate_pairing` problem lists | yes; a Sync pairing also needs management |
| `preview_activation` | Exactly what activating a plan would write to each rig, with a `preview_digest` | yes |
| `apply_activation` | Write that preview to the rigs; refuses if anything changed since | yes, plus management |
| `push_activation` | Send an activated plan to remote rigs | yes, plus management |
| `apply_rig_scheduling` | Write a rig's scheduling limits, with the digest `get_rig_scheduling` gave | yes, plus management |
| `save_template`, `delete_template` | Change the shared exposure template library | yes |
| `save_preferences` | Save observing preferences, scheduling defaults such as flats handling, and forecast timings such as download and autofocus times, for global, a site or a rig | yes |
| `start_stack`, `cancel_stack` | Build stack previews for a project, target or filter, each channel of a comet target on the stars and on the comet; stop one | yes |
| `update_project`, `update_target` | Change scheduler settings; send only the fields to change | yes |
| `update_exposure_plan`, `create_exposure_plan` | Change or add an exposure plan | yes |
| `preview_reject_removal` | Start working out the rejects removal would take out; `get_reject_removal` has them, with a `digest` | yes |
| `apply_reject_removal`, `restore_removed_rejects` | Start removing those rejects to the trash with the digest; start bringing a batch back. `get_reject_removal` has the outcome | yes |
| `preview_sync`, `apply_sync` | Preview a pull or push between two open databases; apply it | yes |
| `set_calibration_validity` | Mark calibration frames for later or earlier lights, or clear the mark | yes |
| `solve_astrometry`, `predict_satellites` | Plate-solve a light; predict satellite crossings and check them in the pixels | yes |
| `check_uncalibrated_lights` | A project's lights the library cannot calibrate properly, by night, filter and reason, with a `digest` | |
| `reject_uncalibrated_lights` | Reject them with that digest, so Target Scheduler shoots them again | yes |
| `set_calibration_frame_choice` | Use anyway, keep out, or clear the choice on calibration frames | yes |
| `set_flat_group_override` | Split a flat family's groups at a session, join two groups, or reset the choice | yes, plus management |
| `set_light_flat_choice` | Put lights before or after a change, give them one group's flats, or reset their choices | yes, plus management |
| `pause_job`, `resume_job` | Pause the quality analysis, preview pre-generation, flat measuring or reading frame sites for a database, until Resume or until the server restarts; or resume it | yes |
| `check_calibration_duplicates` | Check the library for exposures recorded more than once; writes nothing | read access, as in the app |
| `repair_calibration_duplicates` | Merge them, with the token of a check | yes, plus management |
| `cancel_calibration_duplicates` | Stop the check or repair; a repair rolls back whole | yes |
| `start_backup`, `cancel_backup` | Back up now (`meta` unless `full` is asked for), never with secrets, to the download area or the schedule's folder; stop the run | yes, plus management |

Jobs return at once. Poll `get_jobs` for one database's jobs, or
`get_activity` for stack builds, WBPP runs and backups across databases.

The server's instructions tell the agent the ground rules PSF Guard keeps
for people: `analyze_sequence` and `get_image_quality` suggest, and nothing
changes until `grade_images` runs; catalog predictions and header values are
not pixel evidence.

## Changing a plan

Plans change the way the app changes them. Read the plan (`get_plan`) or its
framing (`get_framing`), change the object, and save it whole with
`save_plan` or `save_framing`; a save made since you read it refuses, so
read again and redo the change. Saving changes nothing on a rig. To put a
plan on the rigs, `preview_activation` shows exactly what each rig's Target
Scheduler database would get and returns a `preview_digest`;
`apply_activation` writes it only if nothing changed since that preview, and
`push_activation` sends it to rigs on other machines. Both need write access
and a server started with `--allow-database-management`, as the app does.

## Plan and follow a night

Read each rig's nights with `get_night_plans`; with `schedule` set, each
night lists what the rig's runtime would shoot and when. `get_live` shows
what each rig reports doing now, with tonight's clear hours and schedule.
The times in `get_live` are when the server received each report, so check
`connectivity` before treating a report as current.

To change a night:

- **Mark nights.** Read `get_night_marks` for the site or the rig, then call
  `save_night_marks` with the `revision` it returned. A mark is
  `available`, `unavailable`, or `limited` to the hours in `windows`.
  `clear_night_marks` returns nights to the default.
- **Override a Director rig's night.** Read `get_night_overrides` for the
  night, then plan the changed list with `get_night_plans` and
  `override_draft` to see what the rig would shoot. `save_night_overrides`
  replaces the night's whole list.
- **Change a Target Scheduler rig's projects and targets.** Read
  `ts_projects` from `get_night_plans`, plan the changes with `ts_draft`,
  then call `save_target_scheduler_changes`. Each row carries the values
  you read; a row that changed since is refused.

Every save refuses a stale revision. Read again, apply your change to what
you read, and save again.

## Looking into a stack

A typical question is "where does this pattern in the SII stack come from?"
`list_stacks` gives the channel's `job_id`. `get_stack_image` with
`stretch: "background"` shows the pattern; a crop shows it at full detail.
`get_stack_calibration` shows whether some sessions had no flat or a dark
master built from two frames, and the temperatures those frames were shot
at; `get_stack` gives each light's to set against them. `explain_calibration` on one of their lights explains why: a flat set marked
for later lights, flats at another rotator angle, darks of another exposure, or
darks shot warmer than the light. `get_stack` also shows, per night,
whether the frames were dithered: frames that walk one way without dithers
turn anything fixed to the sensor into streaks.

## Build a comet from its frames

An agent can take a folder of comet frames on the server to a color
picture, as a person does in the app:

1. `create_database` with the folder makes a catalog and imports the
   frames. PSF Guard makes the project and target from the frames'
   headers. To add the frames to a catalog that is already open, use
   `start_import` with `image_dirs` instead. `get_jobs` shows the import.
2. `get_target_comet` reports whether the target is a comet. A target named
   for the comet, such as "C/2025 A6 (Lemmon)", is recognized automatically. When the name
   differs, `set_target_comet` with `mark: "comet"` and the comet's
   designation marks it. The server needs Seiza's minor-body catalog,
   which **Settings › Seiza catalogs** installs.
3. `start_stack` builds each channel twice: on the stars, and on the
   comet. `list_stacks` marks each stack made on the comet with
   `on_the_comet`; a median nucleus offset under a pixel or two means the
   stack followed the comet. `get_stack_image` shows either stack.
4. `start_color_picture` joins each channel's comet stack and star stack
   into one RGB or LRGB picture with a sharp comet and sharp stars. It
   needs StarXTerminator on the server. `get_color_picture` follows it and
   `get_color_picture_image` shows it; crop to the head to check the
   nucleus.

To shoot the comet again, `search_sky` lists comets from the same catalog.
`create_plan` with the comet's name makes a plan that follows it; see
[Follow a comet](DIRECTOR.md#follow-a-comet). To frame the tail, read the
comet's `tail_pa_degrees` from `search_sky`, then `save_framing` with the
camera angle and the panel's place as **Comet framing** sets them. For a
comet, a panel's `x` and `y` in `layout.panels` are the camera center's
offset from the nucleus, in frame widths toward the camera's right and frame
heights toward its top. To leave room for the tail above the nucleus, set
`position_angle_degrees` to `tail_pa_degrees` and the panel's `y` to 0.25.

## Flats and their changes

"Why did these lights get last month's flats?" `explain_calibration` with
`kinds: ["flat"]` identifies the family, the change the light sits beside, and
the side its flats came from. `get_flat_groups` shows the rig's groups and
why each split: dust, light pattern, or vignetting against the limits, with
the dust counted by kind (new, gone, moved) and shape (compact, disk,
donut, patch) and the deepest three listed. The counts cover every mark
the comparison found; the route lists only the deepest 12. Dust that
moved only as far as focus travel explains is counted apart and does not
split groups.
`get_calibration_frame` shows one flat's own dust beside its session's.

A person's choices change which flats lights use, and need write access
and database management as in the app: `set_flat_group_override` splits or
joins groups by the sessions' `response_key`, and `set_light_flat_choice`
puts lights on a side of a change by its `key`, which
`get_light_flat_options` lists for a set of lights. A reset identifies the
choice by its `anchor_frame`. Use anyway (`set_calibration_frame_choice`)
needs write access only.

A duplicate repair needs a check first. `check_calibration_duplicates`
starts it; `get_calibration_duplicates` shows the plan and its `token`;
`repair_calibration_duplicates` takes that token and applies nothing if
the library changed since, explaining what changed.

## Backups

`get_backups`, `start_backup` and `cancel_backup` need write access and
database management, as Settings › Storage & backups › Backups does. An agent never handles
secrets: `start_backup` refuses `include_secrets`, whoever signs in, and
writes only to the download area or the folder the schedule already uses,
not a folder of its choosing. It copies the server's settings and stores
(`meta`) unless the agent asks for `full`, which adds every catalog.
Archives are listed without download paths, and `api_get` reads no
`/backups` route. A person downloads an archive, or makes one with
secrets, from Settings. Restore is not offered.

## Try it with curl

```bash
TOKEN=psfg_…
curl -s https://guard.example/api/mcp \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call",
       "params":{"name":"list_databases","arguments":{}}}'
```

## Notes for operators

- The URL must end in `/api/mcp`. The bare host serves the app: it answers
  a POST with 405 and a note giving the right URL, so a client given the
  wrong URL fails with that message.
- The endpoint sits inside the API router, so the login middleware, the
  read-only role, and the database-management gate apply to it as they do
  to the UI.
- Requests are stateless. There is no MCP session to expire; revoke the
  token to cut an agent off, and it stops with the next call.
- Revoking a user's account revokes that user's tokens.
- Tokens live in `auth.json` beside the database registry as SHA-256
  hashes. The CLI edits the file; restart the server for a CLI change to
  apply. Tokens minted in Settings apply at once.
