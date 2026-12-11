# Quality Screening: Image Conditions & Astrometry

PSF Guard can automatically screen light frames for problems that ruin
integrations but slip past conventional grading: trees or a dome edge
occluding part of the field, small clouds passing through, thin veils that
dim the whole frame, errant light, and static glow at the field edge. Every
verdict can be rendered as an annotated diagnostic image showing exactly
which part of the frame drove the decision.

When the scan has catalog target context, fresh pixel-derived plate
solutions also catch images captured away from the intended field, pointing
jumps, tracking drift, and deterministic solve failures. See
[Astrometry quality grading](ASTROMETRY_QUALITY.md) for target provenance,
failure semantics, score caps, and the guarded regrade workflow.

All pixel detections are classical statistics — no machine learning or
training data. An explicit server **Analyze Quality** run may download and retain
orbital elements needed for satellite checks. Merely opening Sequence Analysis
and CLI regrading remain cache-only. Thresholds were calibrated against real
sessions (measured clean-frame envelopes across multiple nights and filters),
and each detector carries regression tests pinning its behavior.

## Why global metrics are not enough

Star count and HFR — what conventional graders use — barely move when a
frame is partially ruined. Measured on a real session where a tree line
progressively occluded the field:

- Frames with a visibly occluded corner kept **star counts within normal
  variation** (the rest of the field is fine).
- **HFR stayed flat (~2.6) until the frame was more than 60% occluded** —
  the surviving stars are still in focus.
- A thin cloud veil dimmed every star by 37% while star count, HFR, and
  background all looked normal — the frame was Accepted by the capture
  software's own grader.
- N.I.N.A.'s rolling star-count baseline *adapts to* slow occlusions: on the
  measured session it Accepted 31 of 33 occluded frames, including one that
  was 90% blocked.

The screening stack answers with signals that are local (per grid cell),
photometric (flux ratios, not counts), and temporal (each cell compared to
its own history) — with baselines that refuse to normalize slow-growing
problems away.

## The detection stack

| Signal | Catches | How |
|---|---|---|
| **Dead cells** | Occlusion (trees, dome, dew shield) | Fraction of 8×6 grid cells whose star density collapsed vs the frame's own median cell |
| **Transparency** | Thin uniform veils | Median flux ratio of stars matched against a per-sequence reference catalog; 0.7 = whole frame ~0.4 mag dimmer |
| **Localized extinction** | Small clouds | Per-cell flux ratios ÷ global transparency; a passing cloud is a coherent dip in one patch of stars |
| **Star-share drops** | Small opaque clouds | Each cell's *share* of the frame's stars vs that cell's own temporal median (Poisson-aware) |
| **Background rise** | Errant light (headlights, flashlights) | Per-cell background vs the cell's own history, after subtracting the frame's gradient (robust plane fit) |
| **Background fall** | Dark occluders, cloud shadow | Same, downward: something blocking skyglow reads *darker*, not milky |
| **Static glow** | Corner haze, lit occluder edges | Cells brighter than the frame's own gradient model — catches problems present from a session's *first* frame, while a fresh solve masks cells covered by large cataloged emission nebulae |
| **Fresh plate solution** | Off-target frames, pointing jumps/drift, deterministic no-solves | Seiza solves the current pixels; solved centers are compared to the authoritative target, stable framing clusters, and within-segment drift |
| **Satellite prediction + pixel alignment** | Potentially bright satellite trails | A solved WCS plus FITS exposure/site metadata projects cached orbital elements through the shutter-open interval, then a bounded matched-filter search tests the nearby pixels; prediction and aligned-path evidence remain separate |

The signals feed two comparisons:

- **Session comparison** ranks frames from one capture run. It catches a
  cloud, focus change, or tracking loss within a night.
- **Target/filter stack comparison** ranks all frames that could enter one
  stack across capture runs. It can expose a whole weak night that looked
  stable by itself. It compares only frames with matching exposure, gain,
  offset, binning, readout, and sensor-region metadata.

Both scores run from 0 to 1, shown as 0 to 100 on the chips. They are
relative ranks, not verdicts. Catalog star count, HFR, eccentricity, SNR, and
background use a robust good reference with a no-penalty band for normal
variation. Star count is measured against the sequence's 90th percentile and
HFR against its 10th: at the calibrated penalty, a frame loses nothing within
10% fewer stars or 5% more HFR, and that term reaches zero at 40% fewer stars
or 30% more HFR. When a fresh solve places a large
cataloged emission region in the field, raw background receives no score
weight: lower can mean lost target signal, not a better frame. Matched-star
transparency still detects that loss. Missing signals receive no weight.
Fresh spatial, photometric, and plate-solve results add pixel evidence when a
quality scan has run.

Capture software rarely records an SNR, so a quality scan measures one from
the frame's photometric zero point: the catalog magnitude of a star that
gives one ADU per second. The scan measures up to 80 of the brightest
unsaturated stars in a wide aperture (five times the frame's HFR, with a sky
annulus from six to eight), judging saturation on the raw pixels because a
deep frame clips hundreds of its brightest stars. After the plate solve it
places Gaia stars with the frame's own solution, matches them to the measured
stars, and takes the median of magnitude plus 2.5·log10(flux per second).
The SNR is the flux that zero point promises divided by the pixel-to-pixel
sky noise.

Cloud, haze and dew lower the zero point, and a brighter sky raises the
noise, so the SNR falls with either. Soft focus does not move it: a wide
aperture holds a star's light whatever its size, which HFR already scores. The
zero point needs no reference frame, so different nights and both sides of a
meridian flip compare directly; scoring still compares it only between frames
of the same exposure and settings. It needs a fresh plate solve and a Gaia star
catalog. A Tycho-2 catalog mixes two bands and is not used. A value in the image
metadata is used as recorded. Frames scanned before this measurement existed
have no SNR until **Rescan All Quality** runs.

A low relative score alone gives no cause and does not recommend rejection. The
UI labels catalog-only results as **Catalog-relative score** and shows which
comparison produced them. A frame gets a cause such as clouds, obstruction,
focus drift, tracking error, or off-target only when that detector has enough
evidence. Reviewed rejection recommendations use those causes, not the score
alone.

One absolute exception: a frame whose star measurement found **zero stars**
is capped at a condemned score with a **No Stars Detected** cause, even when
it has no sequence peers — zero stars in a light frame is direct pixel
evidence of clouds, trailing, or an obstructed aperture, not a normalization
artifact. A frame with no star measurement at all is never capped; grading
does not punish an image because an optional scan has not run. Two
measurements that disagree do not cap a frame either: when the quality scan
finds no stars where the capture software counted 20 or more, the scan failed,
and its star count, HFR and dead cells for that frame are dropped, so the score
renormalizes around them. The same holds the other way round.

**Soft stars** are judged against the whole target, not the night. A frame's
HFR is compared with the best of its target and filter across every night
(the 10th percentile, once a capture profile has ten measured frames).
Against its own night, a whole night of poor seeing or lost focus looks
normal; and as one part of eight in the score, an HFR twice the best still
left a frame near 0.8. From 1.5× the best the score is capped, falling to the
condemned score at 2× and beyond, with a **Soft Stars** cause. From 1.75× the
frame also gets an `[Auto]` reject recommendation, so stacks leave it out. On
one rig's catalog, 96.7% of frames sat within 1.3× of their best, and 1.5%
beyond 1.5×.

The scan also refuses to record a zero it cannot trust. A frame written within
the last hour whose data ends in a long run of one value is taken as a copy
still under way (Windows copies, sync tools and moves between volumes create
the file at full size and fill it in after), and is measured on a later pass,
once the finished copy changes the file. And before it records no stars, the
scan runs HocusFocus on the same pixels. If that finds 20 stars or more, the
frame has stars and is poor, not starless: the scan records HocusFocus's
count under HocusFocus's name, and the frame scores on it like any other
count. A frame with a few dozen stars beside frames with hundreds scores
low. HocusFocus measures HFR on another scale from N.I.N.A. Fast, so that
frame's HFR is shown in its details but not scored, and neither number is
written back into the catalog's metadata. The frame's details say "N.I.N.A.
Fast found no stars; HocusFocus found 68, used instead".

### Stars and HFR: N.I.N.A.'s or PSF Guard's

A frame can carry two star counts and HFRs: the ones N.I.N.A. recorded
during capture, and the ones PSF Guard's quality scan measured. The scan
uses each rig's detector and profile settings (see
[How the scan detects stars](#how-the-scan-detects-stars)). Its results can
differ from N.I.N.A.'s when those settings differ from the capture settings.
Import the N.I.N.A. profile to include its autofocus crop, brightest-star
count, autostretch and Hocus Focus options. Image Information shows both values,
and cards show the one scoring used. A small superscript letter marks the source of each value: **N** for
N.I.N.A. and **P** for PSF Guard.

**Stars and HFR** in the Scoring control, and **Measured by** under
Settings › Review › Grading & display › Sequence scoring, choose the source.
PSF Guard is the default. The choice decides:

- which value Max HFR and Min stars judge, and the zero-star cap;
- which values frames are compared on for HFR rise, star loss and soft
  stars.

A frame without the chosen value uses the other, and its reject reason
identifies which source was used, such as "Max HFR - 3.46 px (PSF Guard) over limit 2".
Values the scan wrote into an imported frame's metadata count as PSF
Guard's.

Frames of one target and filter are compared on one source, so a frame
measured one way is never ranked against frames measured the other. The
source is chosen for star counts and for HFR separately. For each, the
chosen source is used when at least as many frames have its value as have
only the other's; otherwise the other source is used for every frame. The
Sequence view's Stars and HFR cutoff reads the same source. A
frame without the source in use, such as one whose scan has not run yet,
is left unmeasured, which the score renormalizes around, so a new frame
waiting for its scan does not change how the rest are scored. A failed scan
counts on neither side, so a rig whose every scan fails is scored on
N.I.N.A.'s values. A frame that can never be scanned, because its file is
offline, loses its star dimension once most of its target is scanned. A
scan measured from a file that has since changed, such as a copy still
arriving, is measured again the next time the target is scanned, and the
values it wrote back are replaced.

How hard event evidence hits the score is adjustable. The **Scoring**
control in the Sequence view scales the score hit from satellite trails,
pointing failures, and temporal anomalies between 0% (ignore that evidence),
100% (the calibrated default), and 200% (double the hit). Setting the
satellite penalty to 0% turns satellite-trail checking off: trails neither
lower the score nor drive reject recommendations, though a pixel-confirmed
trail still shows as a warning — useful when trails are removed during
stacking anyway. The CLI equivalent is `screen-fits --ignore-satellites`.

**HFR rise** and **Star loss** set, the same way, how hard a frame is marked
down for an HFR above, or fewer stars than, the sequence's good frames. The
scale divides both ends of the band above: at 200% a frame loses score from
2.5% more HFR and reaches zero at 15%, at 50% the band doubles, and at 0%
standing behind the good frames costs nothing. A sudden drop in stars or
jump in HFR from one frame to the next is a temporal anomaly, which the
**Temporal anomalies** penalty scales, whatever these are set to. Unlike
the Max HFR and Min stars limits below, these keep the score graded and
relative to the night.

The same control sets optional **reject limits**, fixed cut-offs like
N.I.N.A. subframe selection: **Max HFR** rejects any frame whose measured
HFR is over it, and **Min stars** rejects any frame with fewer detected
stars. Both judge the source chosen under **Stars and HFR**; see
[Stars and HFR: N.I.N.A.'s or PSF Guard's](#stars-and-hfr-ninas-or-psf-guards).
Both are off by default. Limits judge each frame on its own, whatever the
rest of the sequence looks like: a frame past a limit is capped at a
condemned score and gets an `[Auto]` reject recommendation. A frame missing
the measurement is exempt. The CLI equivalents are `screen-fits --max-hfr`
and `--min-stars`.

A third absolute check is always on: **sensor temperature**. A frame whose
sensor ran more than 10 °C warmer than the median of its capture session,
or more than 20 °C above the cooler's recorded set point, is capped and
recommended for rejection the same way, with a `Sensor Temperature` issue.
Dark current and hot pixels climb steeply with temperature, and no dark
shot at the set point removes them, so a cooler dropout ruins a frame even
when its stars still measure well. Colder never flags, and a frame without
a temperature reading is exempt. Target Scheduler records the temperature
and set point per exposure; PSF Guard imports carry the sensor temperature
from the FITS header. API callers can change the margin with
`sensor_temp_tolerance_c`.

### How the scan detects stars

The quality scan measures each frame's stars the way its rig's N.I.N.A.
did, so its star count and HFR compare with the ones N.I.N.A. recorded.
Choose how in **Settings › Review › Grading & display › Star detection**.
The **Default** row applies to every rig without settings of its own. Each rig an open database records has a row below it, labeled as in
Settings › Processing › Calibration › Rigs. A rig's row uses the default
until you clear **Use the default** on it.

Each row has four choices:

- **Detector**: **Auto** (the default), **N.I.N.A.** or **Hocus Focus**.
  Auto uses Hocus Focus for a frame when N.I.N.A. recorded an FWHM for it
  and the frame's header shows N.I.N.A. 3.2 or earlier. N.I.N.A.'s own
  detector records no FWHM before 3.3, so a number there means Hocus Focus
  measured the frame. Auto uses N.I.N.A.'s detector for every other frame.
- **Sensitivity**: **Normal**, **High** (the default) or **Highest**, as set
  in N.I.N.A.'s imaging options. N.I.N.A. has used High by default since
  October 2023.
- **Noise reduction**: **None** (the default), **Normal**, **High**,
  **Highest** or **Median**, as in N.I.N.A. Sensitivity and noise reduction
  apply to N.I.N.A.'s detector only, so they are disabled when the detector
  is Hocus Focus.
- **Hocus Focus version**: **3** or **4** (the default). Hocus Focus 4 was
  released on 2 July 2026. The version is disabled when the detector is
  N.I.N.A.

N.I.N.A.'s detector measures stars as the N.I.N.A. release that wrote the
frame does, read from the header's `SWCREATE`: 3.1, 3.2, or 3.3 for 3.3 and
later. A release before 3.1 measures as 3.1. A frame from other software,
or without `SWCREATE`, measures as 3.2. High sensitivity also reads the
image scale from `FOCALLEN` and `XPIXSZ`, as N.I.N.A. reads it from the
profile. Hocus Focus picks its preset for the rig from the same scale.
PSF Guard reads these headers from the frame's own light, even when the
scan measures its calibrated copy: a copy's software and rig keys belong to
the calibration, not the capture.

Click **Save star detection**. PSF Guard uses the new settings at once:
each frame whose detection changes counts as outdated, and the next quality
scan or quality backfill measures it again. Until then, scoring does not use
that frame's earlier scan values. **Reset default to N.I.N.A.'s** puts
N.I.N.A.'s own defaults back in the Default row; click Save to keep them.

#### N.I.N.A. profiles

N.I.N.A. and Hocus Focus have more settings than the four above, and they
change what N.I.N.A. records: the autofocus crop and **Use brightest n
stars** in N.I.N.A.'s autofocus options (N.I.N.A. applies both to every
frame, not only to autofocus), the autostretch, and Hocus Focus's own
options. PSF Guard can record them for each N.I.N.A. profile, from a date
on, and measure each frame with the settings in effect when it was taken.
The catalog records each frame's profile.

PSF Guard records a profile's settings in two ways:

- The PSF Guard Sync plugin or Director plugin sends them as it captures.
  PSF Guard stores them only when they differ from the settings already
  recorded for that date, whichever plugin or import recorded those. A rig
  that runs both plugins records each change once.
- You import a profile file. Under **Import N.I.N.A. profile**, choose the
  **Profile file** from N.I.N.A.'s profile folder, the **Hocus Focus
  version** it ran, and whether it **Applies to** **All frames** or
  **Frames from** a date. Click **Read file** to see what PSF Guard read,
  then **Import profile** to store it. To record a change, such as a new autofocus
  crop, import a copy of the profile with the new value from the day it
  changed.

Each profile under **N.I.N.A. profiles** shows its recorded values, which
frames they apply to, and where they came from. **History** lists every
record with the frames it applies to, and **Delete** removes one. **Set by
hand** gives the profile the four choices above instead of its records.

A dated record always applies from its date on, whatever was imported
later. An import for **All frames** therefore applies only to frames from
before the profile's first dated record. **Read file** lists each record that
will still apply, such as "Sync plugin record still applies from Sep 1,
2026". To change those frames as well, delete
the later records or import from their dates.

A frame takes the first of these that applies:

1. its profile's settings set by hand;
2. its rig's own row;
3. its profile's newest record in effect when it was taken, or, for a frame
   taken before every record, the earliest record;
4. the **Default** row.

A plugin sends its first snapshot after the frames already in the catalog
were taken, so those frames use it too. When the settings were different
back then, import the profile as it was, from the dates it applied.

A profile's record selects Hocus Focus or N.I.N.A.'s detector, but on
frames from N.I.N.A. 3.2 and earlier the catalog decides: an FWHM means
Hocus Focus measured the frame, and `NaN` means it did not. Hocus Focus's
options follow Hocus Focus 4's own rules: Simple mode derives them from its
preset, and Advanced mode uses the stored values, with Hocus Focus's
defaults for the rest. PSF Guard does not reproduce Hocus Focus's per-filter
settings, structure dilation, or donut detection; an import that finds them
reports this. N.I.N.A. applies **Use brightest n stars** to every frame's HFR
with either detector, but PSF Guard cannot yet reproduce it for N.I.N.A.'s
own detector, so on a rig that sets it and does not run Hocus Focus, the
HFR can differ from what N.I.N.A. recorded.

A new or deleted record counts as a change of settings: the next quality
scan measures the frames it affects again.

When N.I.N.A.'s detector finds no stars in a frame, the scan asks Hocus
Focus, as before. If Hocus Focus finds stars, the frame scores on Hocus
Focus's star count but not its HFR, which is on another scale. A frame
measured with Hocus Focus because its rig's setting chose it scores on both.

To check the settings on frames without a server, run
`psf-guard --database schedulerdb.sqlite analyze-fits <folder> --scan`. It
measures each frame the same way and prints a JSON line with the scan's
values beside the N.I.N.A. values in the frame's database row, matched by
file name. It opens the database read-only. `--scan-detector`,
`--scan-sensitivity`, `--scan-noise-reduction` and `--hocus-focus-version`
take the stored values (`auto`, `nina`, `hocus_focus`; `normal`, `high`,
`highest`; `none`, `normal`, `high`, `highest`, `median`; `v3`, `v4`).

### Scoring defaults

**Defaults and the current view.** Every view starts from the server's
scoring defaults, set in **Settings › Review › Grading & display › Sequence scoring**. The server
keeps one copy for everyone who uses it, and automatic stack builds score
with it too. Only an editor can change it. Each field shows
its built-in value, and **Reset to built-in defaults** brings back the
calibrated scoring: every penalty at 100% and no limits. A change in the
toolbar applies to the current view only. The control then reads
**Scoring (changed)**, and its popover offers **Save as default**, which
makes the view's values the server's defaults, and **Reset to default**,
which returns the view to them. A viewer cannot save defaults: **Save as
default** stays disabled for them.

The same rules hold in the toolbar, the address and Settings, and the server
checks them too: a penalty from 0% to 200% in steps of 10%, a Max HFR above
0 and up to 100 pixels, and a Min stars that is a whole number from 1 to
1,000,000. Either limit may be empty, which turns it off. A value outside
them is refused and shown, never quietly changed.

Once any value differs from the defaults, the URL stores all of them:
`penaltySatellite`, `penaltyPointing`, `penaltyTemporal`, `penaltyHfrRise`,
`penaltyStarLoss` (1 is 100%), `maxHfr` and `minStars`, with `off` for a limit turned off. A link therefore
scores the same for whoever opens it, whatever their defaults. A reload, the
project's other targets, Images, the detail view and Stacks keep the view's
scoring, so a frame scores the same everywhere in the project. Those views
show **Scoring (changed)** with a **Reset**, and Stacks says beside **Build**
which values a build will use. A stack records the scoring it picked its
frames with, and shows **Out of date — scoring settings changed** when the
view scores another way. Automatic refreshes score with the server's
defaults, so a card they build matches every view that keeps the defaults.
Moving to another project or database drops the view's scoring, and the
defaults apply there.

**Saving new defaults.** The new values apply to each view when it next
loads them, and to automatic builds at once. When automatic stack previews
are on, saving values that differ refreshes every database's projects after
the arrival delay, so their stacks are built with the new scoring; with
**Also stack channels that have no stack yet** on, that refresh also stacks
recent channels without a stack. `GET` and `PUT /api/settings/scoring` read
and set the defaults.

**From an earlier version.** Each user or browser used to keep their own
defaults. The first page an editor opens after the update, while the
server has no copy, saves that editor's values to the server, built-in
values included. That first editor decides: a later editor's own older
values are not copied over them, and a viewer's never are. Signed in, the
values come from the user's account; otherwise from the browser.

The zero-star cap does not scale: a frame measured to have no stars is
ruined whatever the setting. API callers pass `penalty_satellite`,
`penalty_pointing`, `penalty_temporal`, `penalty_hfr_rise`,
`penalty_star_loss`, `hfr_reject_above`, or `star_count_reject_below` on the
analysis endpoints.

Capture sessions split at a Target Scheduler session change, a capture-profile
change, or a 60-minute gap. Where a target and filter hold frames from two or
more Target Scheduler profiles, each profile forms sessions of its own and is
part of the capture profile, so two rigs merged into one catalog by Sync are
scored apart even at the same exposure, gain and binning. The profile stands in
for the camera and telescope: catalog rows do not record them, and reading
every light's header would make scoring slow. One rig kept under two N.I.N.A.
profiles is therefore scored as two. With one profile, nothing changes: rows
with no profile, which Target Scheduler leaves on frames from before it
recorded one, score with that profile's rows as they always did. Beside two
or more profiles, rows with no profile form a set of their own. Frames measured from calibrated pixels (a light
cataloged from its [calibrated copy](design/calibrated-subs.md), or measured
from one) form sessions and stack comparisons of their own, since their
background, flux, and star counts differ from raw frames of the same sky. CLI screening still reports **OK**, **WARN**, and
**REJECT** verdicts for its file-screening workflow.

## Quick start

```bash
# Screen a night of lights (no database needed)
psf-guard screen-fits "/path/to/2026-06-30/LIGHT"

# Render an annotated diagnostic PNG for every WARN/REJECT frame
psf-guard screen-fits "/path/to/LIGHT" --annotate /tmp/diagnostics

# Add target-aware astrometry and propose/write supported [Auto] rejections
# (dry-run first; frames matched by filename AND capture timestamp)
psf-guard screen-fits "/path/to/LIGHT" --regrade-db my-db-slug --dry-run
psf-guard screen-fits "/path/to/LIGHT" --regrade-db my-db-slug

# Then archive the rejected files out of your stacking tree
psf-guard move-rejects --db my-db-slug
```

From the **web UI**: choose one target. **Analyze Quality** appears in the
Images grid or Sequence view when that target/filter has new frames or cached
results from an older quality model. It stays hidden when every frame is up to
date. Use **Rescan All Quality** in Settings when you need to force a full
rescan. The target scan runs spatial/photometric screening and fresh plate
solves in the background, then
refreshes the sequence scores. The header's background jobs chip counts the
scan while you move between views, in every database; hover or click it for
the frame and solve progress. A database-wide analysis, or the analysis of
new frames, steps aside while you work: while a scan, build or plate solve
you started runs, the chip lists it as **waiting** under **Automatic**,
with what it waits for and how far it had got, and it goes on when your
work ends. A scan you
start on the same database is listed above the analysis, which waits for
it. A scan whose frames failed leaves a note there,
with a link to the target's sequence, until you dismiss it; with nothing else
running the chip reads **Finished with errors** until then. Results persist
across restarts. The
sequence analysis shows coverage badges, classifications, solved-center
scatter, a session view, and an all-session stack comparison for each filter.
In its score chart, a dot under each bar shows the frame's grade: green for
accepted, red for rejected, faint gray for pending. The dots follow grading,
undo, and redo.
Click a suspect pill in the summary (cloud events, focus drift, tracking
issues, off target, or unsolved) to list its frames in strip order, with each
frame's time and score. Click a frame to move the cursor to it without
changing your selection. Click the pill again or press Escape to close the
list. Each filter's **All sessions** tab starts its row and uses the filter's
color.

The summary and score chart stay below the toolbar as you scroll through
frames. An open suspect list overlays the chart and scrolls independently,
so opening or closing it does not move the page. PSF Guard scrolls the
current frame below the toolbar and open list to keep it visible.
On a short window, such as a phone in landscape, the summary and chart
scroll with the page if docking them would leave less than roughly half the
window for frames. Phone layouts use smaller summary text and a shorter chart.

The **Solved pointing** chart plots solved frame centers around the target
and marks the current frame with a ring. Click a point, or focus it and
press Enter, to move to that frame. Arrow-key navigation continues from
that frame. Click the chart heading to collapse or expand it. The collapsed
heading shows counts for solved frames and pointing issues. PSF Guard
remembers the collapsed state in the current browser.

When analysis finds a cause, the same reason and supporting evidence appear on
the Sequence card, the matching Grid card, and the image detail panel.
For a localized finding, image detail also offers **Show affected regions**.
The optional overlay marks the measured 8×6 scan cells behind the finding and
shows a legend for low star coverage, dimming, star loss, background shifts,
or glow. Whole-frame findings, such as a thin uniform veil, do not offer a
region overlay because the scan has no local boundary to draw.
Grid reuses one target, project, or database-wide scoring request. **All
Projects** scores each target/filter group on its own; it never compares frames
from unrelated targets. This request reads stored metadata and cached evidence
but does not start the full FITS quality scan. Grid states how many visible
images remain unscored because they lack a comparable sequence or enough
evidence.
The stack comparison scores only capture profiles with at least three matching
frames across two sessions. It reports profiles without enough matches instead
of assigning them a perfect score. Stack previews use the same cross-session
score when choosing a reference frame; profiles without enough matches keep
their session score.
The **Cutoff** in the Sequence toolbar measures the **Score** (0 to 100, as
the chips show it), **Stars** or **HFR**. The chart's bars, its dashed line,
the slider and the marked cards follow the measure chosen. The Stars and HFR
sliders run over the readings in the session on screen, and their cutoff
starts where the score's own star or HFR term reaches zero under the view's
**Star loss** or **HFR rise** penalty: at 100%, 40% fewer stars than the
session's 90th percentile, or an HFR 30% over its 10th. Fewer stars and a
lower score fall below the cutoff; a larger HFR falls above it. The address
keeps the measure as `cutoffBy` and each measure's cutoff on its own key, so
switching back finds the cutoff where you left it: `cutoff` holds the score
as 0 to 1, as older links do, and `starCutoff` and `hfrCutoff` hold a share
of that reference, such as `starCutoff=0.75` for three quarters of the
90th-percentile star count. A Stars or HFR cutoff therefore means the same
on every session tab and filter, however their readings differ, and one
left at its default stays out of the address.

Use the **Select** pill to pick frames by a rule: past the cutoff, clouds or
obstruction, off target, failed plate solve, recommended rejects, or poor
calibration. The cutoff rule takes its name from the measure: **Below the
cutoff**, **Fewer stars than the cutoff** or **HFR above the cutoff**. Each
choice shows how many frames it selects in the view on screen. A rule stays
active, and the URL stores it as `selectRule` beside the cutoff: moving the
cutoff, changing its measure, rescoring, or opening another session tab
selects again without choosing the rule a second time. Frames clicked by hand
stay as you left them when the rule selects again. **×** beside the pill
turns the rule off and keeps the frames; **Clear** empties the selection and
turns the rule off. Rejecting a selection always opens a per-image review
before anything is written. After the reject the rule stays on with nothing
selected: a rule never picks a frame already rejected, so its counts show
what is left to reject. Undoing the reject puts the frames back in the
counts, not in the selection.

### Dates are nights

The **Date**, **Filter + Date** and **Project + Date** groups in Images are
observing nights. An evening and the small hours after it share the date the
evening began, wherever the site is. A light's night splits at its rig's
local noon, as calibration splits its frames' nights (see
[calibration libraries](CALIBRATION_LIBRARY.md)): the rig's **Night starts
at noon in** setting, else the site longitude its frames record, else their
clock. A light finds its rig through its Target Scheduler profile, which
calibration and light imports bind to the rigs shot under it; where a
profile's rigs disagree, a setting beats a site, a site beats a clock, then
the split most of them share. A light whose profile no rig is bound to
splits at the global night setting if there is one, else where every placed
rig of the catalog agrees, else where the catalog's nights split: the middle
of the longest stretch of the day in which it never captured, which
`/stats/overall` reports as `night_boundary_seconds`.

The image list names each light's night as `night`, so Images, Sequence's
marks and the image detail's next and previous all walk the same nights.
The calibration reports, the calibration health behind the chips and the
image detail's calibration account name a light's night the same way, so
a report's night links to the same lights and a same-night flat is the
one Images would show beside it. The AstroBin
export and the sky coverage still split at the catalog's split.

**Nights end** in Settings › Processing › Calibration chooses **At each rig's noon**
(the default) or **Same time for all rigs**, the catalog's daytime gap
when nothing is shot, for every
rig or, as a rig's own setting, for one rig's lights; a light no rig is
bound to follows the global choice. The server keeps it, so every view
and viewer splits alike. **Nights end** in the Images and Sequence
View panel shows the other split in that view alone: the link carries it
as `nights=rig` or `nights=catalog`, the image list and the calibration
reports name their nights by it, and the View button says **nights:
same for all rigs** or **nights: each rig's noon** while it differs from
the setting. Choosing the
setting's own split there clears it.

A link that names no group by today's keys but names one by the UTC date
older versions used opens the nights holding that date's frames. A date that
is a night's key today names that night alone, so folding a night stays
folded even west of Greenwich, where a night's small hours fall on the next
night's date. The boundary moves only when frames arrive in an hour the
catalog had never captured in. That can move some frames to the neighboring
night, and a link referencing only nights that no longer exist opens the
default groups.

### Night and hour marks

Images and Sequence mark where the frames cross into another night or hour,
so a long grid that wraps across many rows still shows the time passing. A
line runs down the gap before the first frame of a night, with the night's
date above it, and every other night takes a faint band behind its cards.
Nights split at each rig's local noon (see above), not at midnight.
Thinner lines mark the hours, in the time the cards show: every hour while
frames come every ten minutes or faster, every two or three hours for longer
exposures, and none when even three hours would hold fewer than six frames.
The marks sit in the gaps and behind the cards, so no card moves for them.
Under a Date grouping each group is one night, so only the hours are marked.
**Marks** in the View panel, or **Night and hour marks** in Settings ›
Review, draws nights and hours, nights only, or no marks; the choice is kept
with the other review preferences and changes both views.

### Simplified cards

At small thumbnail sizes the score, chips and overlays can cover much of a
preview. A simplified card shows only its preview and one line of facts:
filter, time, HFR and stars, with a dot before the filter for the grade
(green for accepted, red for rejected, a ring for pending). It hides the
score, the score and calibration chips, the category label, the copy mark and
the reason button. It also hides the status, reason and signal lines, and
draws a thinner border. Open the image to see the rest.

Images and Sequence each have their own choice of which cards are
simplified: **Simplify** in the view's View panel, or **Simplify cards in
Images** and **Simplify cards in Sequence** in Settings › Review.

- **Small cards** (the default): cards narrower than 240 pixels.
- **Small and medium cards**: cards narrower than 400 pixels.
- **All cards**: every card, at any size.
- **Off**: no card.

The width counts, not the size setting: in a narrow window, cards stretch to
fill each row, so cards at the same size setting may be wider than the limit.
A mosaic's sequence follows the Sequence choice. The choices are kept with
the other review preferences.

### Order and new frames

Images and Sequence show frames in capture order. **View › Sort › Newest
first** turns them around, and the View button is marked while it is on:

- **Images**: the frames in each group run newest first. The groups keep
  their place: Date and Session groups already start with the newest night,
  and Filter and Project groups stay A to Z, so they do not move about as a
  night's frames arrive. Under Filter + Date, each filter's newest night
  comes first. A group split by exposure keeps its exposures in the order
  they were first shot, as under oldest first; only the frames in each
  turn around, so the exposures do not trade places as frames arrive.
- **Sequence**: the strip runs newest first, and the session tabs too, with
  each filter's **All sessions** tab still first and the filter shot last
  leading. The score chart keeps time left to right. A mosaic's sequence
  follows the same order.

The arrow keys, `Space`, Shift-click ranges, Compare and the detail view's
next and previous follow the order on screen, and a view with no current
image opens on its first card. Selection rules pick the same frames in
either order.

What a flip does with your place depends on whether you have moved:

- **Not yet**: the cursor is still on the first card the view chose, and
  that card is in sight. The page stays where it is, and the cursor moves
  to the new first card. On a phone, where the Images toolbar scrolls with
  the page, the View panel stays in view.
- **Moved**: you used the arrow keys, clicked a card, or scrolled the first
  card out of sight. The current image, the selection and the current
  card's place on screen stay.

The order can also change by itself: a signed-in user's saved order can
arrive after the frames have drawn, and another tab can change the saved
order. A view you have not moved in treats that as a flip at rest: the page
stays and the cursor goes to the new first card. Otherwise the current card
stays current and is brought into view if the change left it off screen.

The URL stores the choice as `order=newest`, shared by both views. The
last choice, like the grouping and the thumbnail size, is remembered and
fills in a link that names none, such as a project opened from the Library.
Each view has its own thumbnail size: `size` in the address is the size of
the view it names, and the header leaves it behind when it moves to another
view. A link that names open groups (`expanded`) none of which the view has
any more, such as an All projects link from before All projects grouped by
project, opens the default groups. Group keys name projects by id, so two
projects with one name stay apart, and a link that names a project group by
its name, as older versions wrote it, still opens that group. A list merged
from several databases keys every group by its database too. Signed in to a server with accounts,
these choices follow you to another browser (see
[view preferences](AUTHENTICATION.md#view-preferences)).

A small dot before a card's date marks a frame captured since your last
visit to its project or target from the Library: the frames the Library's
"new" badge counted when you opened it, plus any captured since. Opening the
project from the Library again starts from there, as its badge does. A
project this browser has never listed marks nothing. The mark goes by
capture time, so frames imported late with an older capture time do not get
it.

The user-triggered scan resolves and durably caches suitable orbital elements
for each exposure, then caches exposure-specific crossings. Potentially bright
predictions warn; only a high-risk prediction with a matching pixel trail
creates a reviewed rejection recommendation. Merely opening Sequence Analysis
does not download anything, and CLI regrading remains cache-only.
See [Satellite track prediction](SATELLITES.md).

## Reading the diagnostics

`--annotate` renders each flagged frame with the analysis grid overlaid.
Cells are marked by the signal that fired; the caption strip carries the
verdict, score, per-frame metrics, and the classifier's explanation.

| Marking | Meaning |
|---|---|
| red fill | dead cell — star density collapsed (occlusion) |
| orange fill | localized extinction — stars dimmed (small cloud), labeled with the cell's flux ratio |
| magenta fill | transient drop in the cell's share of stars |
| yellow border | transient background rise (errant light) |
| blue border | transient background fall (dark occluder / cloud shadow) |
| cyan fill | static glow above the frame's own gradient model |

### Occlusion arriving (tree line)

25% of the field's cells have lost their stars; the red region traces the
visible out-of-focus occluder exactly. Note the caption: transparency is
1.01 — the *surviving* field is photometrically perfect, which is why global
metrics miss frames like this.

![Occlusion onset](screening-onset.jpg)

### Heavy occlusion with a stray-lit edge

Half the field is dead and a yellow border marks a cell whose background
rose above its own temporal baseline — the occluder's stray-lit edge
bleeding into a live cell.

![Heavy occlusion](screening-occlusion.jpg)

### The advancing frontier — darkening and brightening at once

Late in the same session: blue borders mark cells reading *darker* than
their own history (the dark occluder blocking skyglow as it advances),
yellow marks its lit fringe. The frontier sits between the dead region and
the surviving starfield.

![Dark/bright frontier](screening-frontier.jpg)

### Thin cloud veil — pure photometry

Same field, 13 minutes apart. Clean frame: 2,973 stars, transparency 1.05.
Veiled frame: 1,417 stars, transparency 0.63 (~0.5 magnitude of uniform
extinction). No cell is tinted because nothing is *locally* wrong — only the
matched-star flux ratios see it. This frame was Accepted by conventional
grading.

| Clean (frame 0025) | Veiled (frame 0034, REJECT) |
|:--:|:--:|
| ![Clean field](screening-veil-clean.jpg) | ![Veiled field](screening-veil.jpg) |

### Static corner glow

A haze present from the session's *first* frame — every temporal detector is
structurally blind to it (the affected cells' own baselines include the
glow), and it stacks into gradient artifacts. The static glow signal
compares each cell against the frame's own gradient model instead: the cyan
cells sit exactly on the haze at 4.7% above the plane. Found because a human
reviewer spotted it in a frame the pipeline had passed; now it's a detector.

Real nebulae can produce the same stable shape. If a fresh pixel-derived solve
projects a large emission nebula across a bright cell, PSF Guard treats that
cell as explained catalog context. It keeps any bright cells outside those
regions. This rule uses solved geometry only; a target name or FITS header does
not suppress the detector. The California Nebula Ha test set drove this guard:
healthy frames held a stable 16-18% residual over NGC 1499, while matched-star
flux still found the dim frames.

![Static glow](screening-glow.jpg)

## Tuning

Defaults were calibrated against measured clean-frame envelopes (42+ frames,
4 nights, multiple filters). The main knobs:

| Knob | Default | Notes |
|---|---|---|
| `--min-score` | 0.35 | Composite score below which a frame is rejected |
| `--dead-cell-rise` | 0.08 | Occlusion onset sensitivity; clean-frame jitter is ≤0.04, so 0.08 is a 2× margin |
| `--session-gap` | 60 min | Splits sequences into sessions |
| `--max-hfr` | off | Reject any frame whose HFR (pixels) is over this, like N.I.N.A. subframe selection |
| `--min-stars` | off | Reject any frame with fewer detected stars than this |
| `--ignore-satellites` | off | Ignore satellite-trail evidence in scoring and rejection; trails still show as warnings |
| glow threshold | 2.5% of sky **and** >30 ADU | The ADU floor rejects weak structure. Fresh solved catalog geometry handles bright, large emission regions that exceed the floor. True haze measured 48–103 ADU. Rig-specific — tune `glow_min_adu` for your camera/exposures |
| transparency threshold | 0.80 | Global veil rejection level |

Safety properties worth knowing:

- **Regrade matching is double-keyed**: filename *and* capture timestamp
  (±10 min) must agree, so screening the wrong directory can never regrade
  the wrong row. Already-Rejected rows are never touched.
- **Fresh pixels are authoritative**: embedded FITS WCS and coordinate-only
  catalog association are never grading evidence. A quality scan plate-solves
  the current pixels, and cache reuse is fingerprinted against the FITS and
  solver resources. Only that fresh solve can exempt a background cell covered
  by a large cataloged emission region; unexplained cells still warn.
- **No-solve abstention**: a deterministic isolated solve failure lowers the
  score but is not automatically rejected without independent degradation.
  Missing catalogs, decode failures, and other operational errors abstain.
- **Bounded baselines**: a run of anomalous frames longer than
  `baseline_freeze_max_frames` (default 15) is accepted as a new steady
  state, so a permanent condition change (moonrise, light dome) cannot
  condemn the rest of a night. Occluded frames stay penalized through the
  absolute spatial term regardless.
- **Sparse-field abstention**: star-grid metrics abstain on legitimately
  star-poor frames (narrowband, short subs on slow optics) instead of
  reporting phantom dead cells.
- **Single-frame blips don't reject**: rise-based occlusion needs an
  adjacent frame to corroborate; photometric small-cloud calls rest on
  multi-star flux evidence and may be single-frame (clouds move).

## Limitations

- The server scan follows each rig's star detection settings, but without a
  recorded profile it cannot know the rig's Hocus Focus options or which
  release took each frame. On four test rigs, N.I.N.A.'s detector at High
  sensitivity matched a N.I.N.A. 3.1 rig's star counts within 3% and read
  HFR about 12% lower. With each Hocus Focus rig's profile imported, Hocus
  Focus 4 matched N.I.N.A.'s star counts and HFR to within 0.2% on frames
  taken after its settings last changed. Frames from before a change
  differ until a dated record gives the settings in effect then. That is
  why a target is scored from one source at a time.
  The scan also measures the brightest unsaturated stars in a
  full-resolution aperture, whichever detector found them, to supply flux
  for photometry. `screen-fits` supports flux photometry with either
  detector.
- The photometric reference requires stars present in ≥50% of a session's
  frames, so it is blind to regions occluded for *most* of a sequence — by
  design; that case belongs to the dead-cell metric.
- Raw one-shot-color FITS files need a recognized `BAYERPAT` header. PSF Guard
  debayers them to luminance for quality measurements; the diagnostics remain
  luminance views.
- The glow ADU floor is rig- and exposure-profile-specific. A future
  extension is cross-session rig-signature baselining (comparing each cell's
  residual pattern against the archive's own signature).
