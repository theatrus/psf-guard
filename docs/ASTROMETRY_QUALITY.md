# Astrometry quality grading

PSF Guard's **Analyze Quality** workflow combines fresh Seiza plate solutions
with the existing sequence, occlusion, photometry, guiding, and grading
signals. It identifies images that were captured away from the intended
catalog target, sequences that lost tracking, and frames whose pixels could not
be matched to the sky.

![Sequence quality analysis showing eleven solved frames with two poor outliers](sequence-quality-astrometry.png)

## Run a quality scan

Choose a catalog target in the **Images** or **Sequence Analysis** view and
press **Analyze Quality**. The header's background jobs chip reports live
progress even if you change views. The background job runs two stages, then refreshes the sequence
scores:

1. spatial and photometric screening for clouds, occlusion, transparency, and
   errant light; and
2. a fresh pixel-derived plate solve for each frame.

Both stages work on several frames at once, as many as **Settings →
Performance → Processor use** allows (see [stack previews](STACKING_PREVIEWS.md#processor-use)).
A scan you start uses the share for work you wait on. Quality backfill and
analysis of new frames use the background share and pause before each frame
while you wait on other work.

The older `/analysis/spatial-scan` API remains as a compatibility alias, but
the UI and new integrations use `/analysis/quality-scan`. Results are cached
per database. PSF Guard checks the FITS size and modification timestamp plus
the Seiza/star/blind-index resource fingerprints before reusing solve results.
A same-name replacement file is therefore never graded from stale WCS.

## What is flagged

| Flag | Evidence | Score/regrade behavior |
| --- | --- | --- |
| **Off target** | The authoritative target is outside the solved footprint, or a short/unclustered departure is at least 20% of the short field dimension away | Pointing score becomes 0; total score is capped at 0.20; rejection is recommended |
| **Stable offset** | At least three consecutive solves form a stable deliberate framing cluster while the target remains inside the solved footprint | Advisory only; no score cap or automatic rejection |
| **Pointing jump** | A short run leaves one framing cluster and later returns to it | Total score is capped at 0.30; rejection is recommended |
| **Pointing drift** | A robust Theil-Sen trend within one contiguous framing segment exceeds the field/scatter threshold after detrending | Affected tail frames are capped at 0.30; rejection is recommended |
| **Rotation skew** | A run of frames sits more than 2° from the rotation the rotator held, and is either shorter than three frames or an excursion that returns to the held angle; compared modulo a half turn so a meridian flip is the same framing. Or, however long the run, the field turned more than 5° from the framing the rest of the target shares while the rotator's reported angle (N.I.N.A. `RotatorPosition`) did not turn with it: a slip, a lost sync, or a camera turned by hand. A turn the rotator reported is framing someone chose; a reading that moves while the field holds still changes nothing in the pixels; and a rotator N.I.N.A. records as disconnected gives no reading | Total score is capped at 0.30; rejection is recommended; stack previews leave the frame out |
| **Rotation off plan** (raised as Rotation skew) | The solved field rotation sits more than 5° from the rotation Target Scheduler planned for the target, compared modulo a half turn so a meridian flip matches the plan. It applies however many frames share the angle, so a whole night or a whole target shot at the wrong angle is flagged | Total score is capped at 0.30; rejection is recommended; stack previews leave the frame out |
| **Plate solve failed** | Pixels decoded and the configured solver had enough information, but no field matched (or too few stars were detected) | Modest score reduction; no automatic rejection unless independent cloud, obstruction, or tracking evidence corroborates it |
| **Solve unavailable** | Missing catalogs/index, decode error, unsupported image, cancellation, or internal/resource failure | Operational error only; no quality flag or automatic grade |

Embedded FITS WCS remains useful for display and overlays, but it is not
grading evidence: a quality scan always solves the current pixels. Coordinate-
only catalog association is likewise kept separate from pixel evidence.

Solved centers are clustered before any offset, jump, or drift decision. A
sustained `A → B` reframing step (or `A → B → C` mosaic sequence) becomes a
new stable framing segment instead of making every later frame look off target
or manufacturing a session-wide drift. A short `A → B → A` excursion is a
pointing jump. Drift is fitted separately inside each contiguous segment.

Each solve's CD matrix gives the field rotation: the direction of celestial
north from image up, and whether the field is mirrored. Within each framing
segment, consecutive frames whose rotation agrees within the tolerance form
a rotation run. A run of three or more frames is a framing the rotator held,
so a re-rotation mid-session is not a fault, just as a pointing cluster of
three is deliberate framing; a run that leaves the held angle and comes back
to it is an excursion, not framing, like a pointing jump. A shorter run is
skew: PSF Guard measures it
against the nearest held framing and flags it, because such a frame overlaps
the rest less and crops the stack.

When Target Scheduler recorded a planned rotation for the target, each
solved frame is also compared with it. The sequence response carries the
planned rotation beside the solved one, with their difference modulo a half
turn (`planned_rotation_offset_deg`, sign-corrected for a mirrored field).
A difference above 5° flags the frame Rotation skew with the reason
**Rotation off plan**, and the card's badge shows the offset as `off plan`.
Target Scheduler's planned rotation, N.I.N.A.'s rotator angle and the solved
rotation use the same convention: the position angle of image up, east of
north. Fresh solves of on-plan frames from four rigs sat within 1.6° of
their plans, on both sides of the meridian. A recorded rotation of exactly 0
counts as no plan, since Target Scheduler and PSF Guard's import both store
0 for a target nobody rotated.

Target Scheduler keeps only the current plan. If you change a target's
rotation after shooting part of it, the frames shot at the earlier angle are
flagged off plan. Stack previews leave a flagged frame out even when its
grade is Accepted. When the angle you shot is the framing you want, set the
target's rotation to that angle, and the next analysis stops flagging the
frames. For a plan Director activates, choose the panel in the plan's
framing and click **Plan at the shot angle**; see
[Mosaic panels](DIRECTOR.md#mosaic-panels).

## Where the intended target comes from

PSF Guard reads a schema-adaptive acquisition context without changing the
catalog schema. Target RA/Dec fields are preferred; equivalent target metadata
and capture-specific intended coordinates are fallbacks when present. Absolute
grading only runs for supported coordinate epochs (J2000/unspecified today).

If no authoritative target is available, solved centers still support
**relative** jump and drift analysis. PSF Guard uses a gnomonic tangent plane
anchored at the first solved frame, which handles RA=0 wrap and polar fields.
It does not label a frame "Off target" without an authoritative target.

### Fix a target stored in the wrong place

When every frame of a target is marked off target but the frames clearly show
the object, the stored target position is probably wrong rather than the
frames. Folder imports used to store the position the mount reported, and a
mount centered by offset rather than synced can report a position a degree or
more from the sky in its frames.

1. Open a frame of the target that has a plate solve from its pixels. In
   **Sky context**, the **Target** row shows **Fix target position** when
   the target's solved frames agree on a position away from the stored one.
   The target can still be in the frame: a wide field can hold a misplaced
   target.
2. Click **Fix target position**. The dialog shows where the target is stored
   and where its solved frames point.
3. Click **Move target**. PSF Guard stores the position the frames agree on
   as the target's J2000 position. The target keeps its frames, grades and
   exposure plans.

Frames rejected with an `[Auto] Astrometry: Off target` reason return to
Pending when their own plate solve agrees with the new position. A frame
whose solve points elsewhere, or that has no plate solve from its pixels,
keeps its rejection. Other grades, including your own rejections, stay as
they are.
Sequence analysis measures from the new position the next time it runs.

Only fresh plate solves of each frame's own pixels count. PSF Guard offers the
move when at least 80% of the solved frames point within a quarter of a field
of one another, and the target is more than a tenth of a field from that
point. A target whose frames point at several places, such as mosaic panels
recorded under one target, stays where it is, and the button does not
appear. The button appears only for accounts that can grade.

When N.I.N.A. uses the database, Target Scheduler points at the new position
the next time it schedules the target. A plan in **Planning** keeps its own
framing; check its center on **Framing**.

### Fix every target's position at once

A catalog imported from a folder of older frames can store many targets in
the wrong place. You can fix them all from Settings instead of opening a
frame of each target.

1. Open **Settings › Databases**. Each database lists **Target positions**
   below its repairs; it shows only for accounts that can edit.
2. Click **Check target positions**. PSF Guard measures every target that
   has lights from its frames' plate solves, by the rules in
   [Fix a target stored in the wrong place](#fix-a-target-stored-in-the-wrong-place).
   The header's job line shows the check's progress, and **Stop** ends it.
3. Review the list. Each target shows how far it would move, how many of its
   solved frames agree, and how many off-target rejects return to Pending.
   The note below the list counts the targets that stay: those already in
   place, those with no frame solved from its pixels, and those whose frames
   point at several places.
4. Click **Move *N* targets**, where *N* is the length of the list. PSF
   Guard measures each target again before it moves it. A target whose position or frames changed
   since the check stays where it is, and the result lists it; click
   **Check target positions** again to review it.

Frames that a quality scan has not solved yet do not count. Run a quality
scan first when many targets show no solved frames.

## Review and apply recommendations

Use **Select Off Target**, **Select Unsolved**, or **Select Recommended**.
Recommended rejection is deliberately two-step: **Reject Selected** opens a
review listing every image, score, proposed `[Auto]` reason, and evidence.
Nothing is written until **Confirm rejection** is pressed.

![Rejection review showing the astrometry evidence and proposed reason](sequence-quality-review.png)

Existing rejected images remain untouched, and UI actions use the normal
undo/redo stack. Reasons are specific and auditable, for example:

```text
[Auto] Astrometry: Off target - score 0.20; offset 36% of field
[Auto] Astrometry: Tracking lost - score 0.30; pointing jump 420 arcsec
[Auto] Quality: Plate solve failed + image degradation - score 0.30
```

## CLI regrading

`screen-fits` remains database-free unless `--regrade-db` is supplied. With a
database, it first matches each raw FITS frame by **basename and capture time
(within 10 minutes)**, loads that image's intended target, runs fresh pixel
solves, adds satellite predictions when orbital elements already exist in the
selected cache root, and feeds the results through the same sequence grader
used by the UI.

```bash
# Inspect proposed writes first
psf-guard screen-fits /path/to/lights --regrade-db my-db --dry-run

# Apply supported recommendations; already-rejected rows are untouched
psf-guard screen-fits /path/to/lights --regrade-db my-db
```

If the server uses a non-default cache root, pass the same location with
`--cache-dir`. CLI regrading never downloads orbital elements; it abstains
from satellite grading when no configured or cached snapshot exists.

An isolated deterministic no-solve is reported and lowers its score, but is
not written as a rejection. Off-target/jump/drift recommendations and no-solves
corroborated by independent image degradation can be written. Operational
solver errors always abstain.

## API and tuning

```text
POST /api/db/{db_id}/analysis/quality-scan
  { target_id, filter_name?, force?, force_spatial?, force_astrometry? }

GET  /api/db/{db_id}/analysis/quality-scan
GET  /api/db/{db_id}/analysis/sequence?target_id=...&weight_pointing=...
```

The POST queues the scan and returns at once with `started: true`; it
returns `started: false` only while the server shuts down. Each database
runs one scan at a time. Scans that people request run in the order they
were requested, before the database-wide analysis. A request for a target
and filter that are already queued joins that scan. Until the scan finds
the frames that need computing, its progress shows `running: true` with the
stage `preparing`. A scan that finds no such frames finishes without
measuring anything, and the GET then shows `running: false`. A request
during the analysis stops the analysis's current target scan at its next
frame; that target is scanned again after the request's scan, reusing what
was already measured.

The rotation skew tolerance is fixed at 2° (the analyzer's
`rotation_skew_tolerance_deg`); no request or setting changes it yet.

The default pointing weight is additive and missing-metric-safe: databases
that have not been scanned keep their previous scores because the remaining
weights are renormalized. Synthetic and API regression tests cover the initial
field-fraction thresholds, deliberate reframing clusters, returned excursions,
and per-segment drift; calibration against additional real rigs and mosaic
panels remains ongoing.
