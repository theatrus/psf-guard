# Calibration libraries

PSF Guard catalogs bias, dark, dark-flat, and flat FITS files beside the Target
Scheduler data. The records live in namespaced tables in the same SQLite file.
The raw frames and generated masters stay on disk.

## Add calibration frames

Add folders that contain calibration files to a database in Settings, then run
**Import**. The dry preview reports light and calibration changes before it
writes anything. `create-db` and `import` use the same header-only scan.

The import recognizes ordinary `IMAGETYP` values:

- `BIAS` or `OFFSET`
- `DARK`
- `DARK FLAT`, `DARKFLAT`, or `FLATDARK`
- `FLAT`

Lights still become Target Scheduler-compatible projects, targets, plans, and
`acquiredimage` rows. Calibration frames do not. They enter these PSF
Guard-owned tables:

- `psf_guard_calibration_schema`
- `psf_guard_rig`
- `psf_guard_rig_binding`
- `psf_guard_calibration_frame`
- `psf_guard_calibration_frame_quality`
- `psf_guard_calibration_master`
- `psf_guard_flat_response`, `psf_guard_flat_comparison` and
  `psf_guard_flat_light_evidence` (see [Flat groups](#flat-groups))

The catalog stores paths, file fingerprints, capture settings, and provenance.
It does not store FITS pixels or master blobs in SQLite. Reading an untouched
database does not create these tables, and a dry run rolls table creation back.

## Rig identity

A stable rig UUID comes from the telescope, camera, sensor dimensions, and
binning signature. A separate binding records each N.I.N.A. profile ID seen
with that rig. Target Scheduler row IDs are not used as calibration identity.

Settings shows each rig and its bias, dark, dark-flat, and flat coverage. A
database copy carries this catalog with its projects and grades.

### Nights

Calibration groups a rig's frames by night: an evening's darks, the flats
shot at dusk and those shot at the following dawn. A frame's night runs
from local noon where it was shot to the next local noon, as N.I.N.A.'s
`DATEMINUS12` folders date it, and takes the local date its evening began.
A dusk or dawn flat run never straddles the split, so it stays one session.
Sessions, flat groups, flat grading, the coverage report, masters' source
nights and export folders all use these nights.

Where a frame's noon falls, first found wins:

1. Its rig's own **Rig's time zone**, then the global one: a
   UTC offset (`night_zone`, below). Automatic by default.
2. The site longitude the frame records (`SITELONG`, the N.I.N.A. profile's
   site): mean solar noon there, 12:00 UTC plus four minutes for each
   degree west. The C925 at 121.16° W splits at 20:05 UTC, 13:05 PDT or
   12:05 PST. A longitude written as 0–360° east, 238.84° for 121.16° W,
   reads the same.
3. The frame's computer clock (`DATE-LOC` less `DATE-OBS`): noon on that
   clock.
4. Its rig's usual place: the longitude its frames and lights recorded on
   the most nights, or, for a profile with no site set, the clock they
   recorded on the most nights. Each night counts once; a tie goes to the
   most recent.
5. The hours in which the catalog's lights are never captured, as Images
   splits nights ([Sky coverage](SKY_COVERAGE.md)). A catalog with no
   lights splits at noon UTC.

A rig is taken to live somewhere: an observatory, or a home its trips come
back to. A frame shot on a trip records its own site and splits where it
was. One that records none, because its file is away or its header comes
from other software, splits where its rig usually is, so a trip neither
moves the home nights nor sticks after it. The server's own time zone never
counts; it often runs on UTC or somewhere else. Daylight saving moves civil
noon by an hour, which leaves the split in the middle of the day; a frame's
own clock is the one it was shot by. A site of 0°, 0° (an unset profile)
counts as none. Set a rig's offset
when its frames record no site and its computer's clock is wrong too, as on
a remote rig kept on UTC. A site past UTC+12 (New Zealand in summer, Tonga)
or close to 180° W still names its nights by their local evening.

Lights keep the nights Images groups them by, so a link from a calibration
report opens the lights Images shows under that date.

An import records each frame's site from its header, and its rig's. For
frames imported before, the server's **Reading frame sites** job reads
their headers: a row in the job line (`Reading frame sites · 812 of 1,867
frames`) with Pause, started when the server starts and after an import, a
hundred headers between commits, stepping aside while your own work runs
and saying what it waits for. **Pause** holds it until you choose **Resume**
or the server restarts; while it is paused, Calibration says so and shows
**Resume**. A frame whose file is away while others are read is marked
and tried again a week later (the server looks hourly for frames that are
due), or when an import brings it. Files that cannot be read before any
other file of the pass is are held back unmarked, and marked once one is
read; when no file of the pass can be read, as when the NAS is not mounted,
nothing is marked and the pass is tried again while the server runs, after
a minute, then two, up to half an hour. The CLI's `flat-groups` reads the
sites on its copy. Until a frame's site is read it splits where its rig
usually is, or as the catalog's lights do. The rigs whose frames found a
site are graded again and queued for flat measuring, which waits for
grading and plans their sessions again: at most every 45 seconds while the
pass reads, so grading does not run once a hundred frames, and once more
when it ends, early or not.
Changing **Rig's time zone** grades again and queues its rigs too.
It picks no frames itself, so it re-keys no master or stack. After an upgrade:

- A session whose frames stay together keeps its id when its date does
  not change. Where only the date changes, flat groups rename the measured
  session in place: its measurement and comparisons stand and nothing is
  read again.
- A run that was split in two becomes one session, graded as one. Flat
  groups measure it once, drop the two halves and compare it again, and
  masters and stacks that took those flats build again. Masters are keyed
  by their frames, so nothing else rebuilds.
- A link to a session whose id changed opens the first page of its list.

On the C925, PSF Guard's catalog copy already split at 20:00 UTC, its
lights' quiet hours, so nothing moved. A copy of that catalog without its
lights split at noon UTC: three dawn flat runs were cut in two (OIII at
104.2° from 04:58 to 05:00 PDT on 2026-08-19 among them) and eight dark
runs crossed noon. Split at the site's noon, none are.

On the Calibration page, when something was shot reads on its rig's
clock, as its frames record it, with its offset: frames in the strip, the
frame panel and the duplicates list, and flat groups' change windows, such
as `2026-08-11 06:23 – 2026-08-12 06:06 UTC−7`, and `UTC−8` once the clocks
went back. A rig with a **Rig's time zone** setting reads on that
offset; one whose frames record no clock reads on the viewer's clock, with
its zone (`PDT`). When the server built a master is no rig's time: it reads
on the viewer's clock with its zone, in Masters, flat groups and the
duplicates repair alike. Night dates are the rig's local dates either way.

## Browse the library

Open the header's **Calibration** tab, between Sequence and Stacks, to browse
sessions, preview frames, compare a frame's measurements with its session, and
inspect the masters built from those frames. The page uses the selected
database, or the first database when none is selected.

On Calibration, the header's **Rig · target** control shows only the rig's name.
The page covers a rig's library rather than one target. For a project shared
by several rigs, the control lists those rigs. Choosing a rig opens that
project's calibration in its database. The URL stores the selected target so
Images can show it again when you return.

### Project scope

Open Calibration from Images, Sequence, Stacks or a project's Calibration
report to see the calibration that project uses. The filter bar starts with
an **M 44 on Askar 120 ✕** chip, and the heading reads
**Calibration · for M 44 · Askar 120**. Opening Calibration from the Library,
the Sky or All projects shows the whole library.

A light's calibration panel also lists frames that matched but were refused,
and missing calibration. Those links open the rig's whole library filtered by
kind and night, so you can inspect frames the project does not use.

For a project, PSF Guard selects calibration with the same rules a stack uses
to build masters or choose masters from other software. For darks, it selects
the nearest complete session. A flat session that could match a light but
would not supply its master stays out of this view; matching alone has no age
limit for flats.

- **Frames** shows the sessions that supply frames to the project's masters,
  including their rig, filter, exposure, settings, nights and excluded frames.
  It follows the selected flat groups, camera angles and sides of a change.
  Corrected flats also include both sessions used to measure the correction
  map. Flats from the far side of a change that a stack records only for its
  cache key stay out of this view.
- **Masters** shows recorded masters whose source frames all belong to the
  set selected for one light, plus masters the project's latest stacks used.
- **Flat groups** shows the families that contain the included flat sessions,
  along with their changes.

A project whose lights span several calibration rigs, after a camera swap or
at another binning, shows all of those rigs. The chip shows the rig count.
The Rig filter starts on the only rig, or **All** when there are several.

Click **✕** on the chip or **Show all of Askar 120's calibration** under the
heading to browse the whole library with the Rig filter still applied. Choose
**All** in that filter to see the whole catalog. **Clear** removes the project
filter and all other filters. Choosing another project in the header updates
the project filter; if you already chose to show the whole library, that view
stays open. The URL stores the project filter as `calProject=<id>`.
**Flat coverage** and **Duplicates** always use the whole library.

The server calculates project scope on a separate database connection, using
light headers saved by the calibration health pass. A background job reads any
remaining headers with the same worker limits as other interactive work. The
page shows how many headers remain and adds calibration as it reads them. The
job stops when no view has requested it for a minute.

The server caches the result until its inputs change: frames, validity marks,
exclusions, flat measurements, recorded masters, settings or the project's
lights. Background grading changes scope only when it excludes a frame. While
one job refreshes the result, the page shows the last cached result.

**Browse calibration** in a project's Calibration report opens this page; the
Library's calibration pill opens that report. **Open Calibration** on a
database's summary under **Settings → Databases & rigs → Overview**, then
**Database & files**, also opens the page. Its URL,
`#/calibration?db=…`, stores the database, tab, filters, session, frame and display
settings, so a reload or shared link opens the same view.

### Sessions and frames

A session is the frames of one kind shot one night with one set of capture
settings: the sensor mode, frame size and binning, and then for flats the
filter and rotator angle, for darks and dark-flats the exposure and sensor
temperature, and for bias the exposure. A temperature or an angle drifts
while a set is shot, so a frame joins a session while it sits within 1.5 °C
(darks) or 1° (flats) of the next; bias is not split by temperature, since
a bias set is often shot while the sensor cools. Nights split at the rig's
local noon ([Nights](#nights)). A session's address carries
its middle temperature or angle rounded to a whole degree, so a link to it
keeps working when a colder or warmer frame joins it, unless that frame moves
the middle across a half degree.

The filters narrow the sessions and their frames: rig, type, filter,
exposure, a temperature range, a range of nights, the grade, whether the
frame is kept out, and frames whose file is not on disk. **Duplicates**
lists exposures recorded more than once instead; see
[Duplicates and their repair](#duplicates-and-their-repair). A frame the catalog
records outside the database's image and calibration folders, as a catalog
synced from another machine may, counts as not on disk: the server never
reads it. The session list
shows the newest night first, each session with its frames counted by grade.
Choosing a session shows its frames as a strip of small pictures, in the
order they were shot unless **Order** says otherwise, and the first one in
the viewer.

← and → move through the frames of a session; ↑ and ↓ move through the
sessions; **C** turns the comparison below on and off. The viewer keeps its
zoom and position while the frames of one session change, so flipping
through them compares the same place, and the last picture stays up until
the next one is drawn.

### Pictures

Each kind is drawn to show what can go wrong with it. A flat is divided by
its own median, per CFA site on a color sensor, and shown as a window
around that level: **Wide** ±50%, **Normal** ±15%, **Tight** ±3%. Bias,
darks and dark-flats are shown as a window around their median of ±30, ±6
or ±2 noise sigmas, so banding shows as stripes and hot pixels as white
points. Pictures are reduced by block means, so a hot pixel stays visible
at any size. **Full size** draws the frame at its own resolution.

**Compare with session** divides a flat by the median of every flat of its
session, each first binned to at most 1,024 pixels a side and divided by its
own median. What all the flats share, dust and vignetting, divides out; what
changes between them, such as drying dew, stays. The window is then ±10%,
±3% or ±1%. It needs three flats in the session. The session's median is
worked out once, which reads every flat of the session, and kept for the
other flats.

**Spots** draws the dust grading measured in the frame, at its shape and
size: a compact or irregular spot as its box, an out-of-focus **disk** as
its rim, a **donut** (dust seen through a central obstruction, as in
an SCT) as its ring and lit hole, and a **patch** of overlapping disks that
would not separate as its box. Nested under Spots, **Large dust** turns
the disks, donuts, patches and vignetting on and off; a **vignetting** shadow
hanging from an edge or corner, such as an off-axis guider's prism, is
drawn where it hangs, as a band along its edge or a quarter disc in its
corner, dashed, and is never counted as dust. Each large mark
carries its shape, depth and, when the frame's header gives the focal
ratio and pixel size, how far in front of the sensor the dust sits and
where that is: `disk 0.33% · ~11 mm, filter/window`. Hover or tap a mark
for its numbers. Against the session, the overlay draws the session's
own dust, found on the stack of its flats, with the number of flats each
shows in; dust this flat does not show is marked so, and what this flat
alone holds, such as a drop of dew drying, is drawn as a transient, not
as dust. Spots and Large dust are kept in the address like the stretch.

The server queues calibration previews alongside light previews. The page
checks their progress through one shared poller and shows each image when it
is ready. The server caches previews and session medians in
`calibration-previews` below the database's cache folder. Cache keys include
the source file's fingerprint, view, size, stretch and drawing method. The disk
limit removes these files along with other previews. The strip and viewer
share one frame read, which costs more than drawing either preview.

### One frame

The panel beside the viewer gives the frame's file, capture time and
settings, its grade and main reason, and the numbers grading measured, each
beside the median of the other measured frames of its session: for a flat
its level, clipped share, noise and spots, read as `15 spots · 3 large
disks`; for a bias or dark its level,
spread, noise, row and column banding and hot pixels. Below them are the
limits the frame crossed, each with its value, the limit and, for a check
against other frames, the number it was compared with.

With an editor account, the panel can keep the frame out of
masters and exports, use a poor one anyway, or clear that choice (see
[Choosing for yourself](#choosing-for-yourself)), mark which lights it
serves (see [Validity boundaries](#validity-boundaries)), and forget it. The
session's header marks or forgets every frame of the session shown.

Forgetting a frame removes its catalog record without deleting its FITS
file. It also drops every master record that used it, including downstream
masters that used one of those masters.

### Masters

The **Masters** tab lists every master the library recorded, newest first:
its kind, filter or exposure, its source frames with their nights and
temperatures, when it was built, and the projects whose latest stacks use
it. Badges mark a bias or dark master built from fewer than five frames
(**Too few frames**), a flat master whose set carries changing spots, one the flat
check set aside, one from other software, and one whose file is gone.
**View** opens the master in the same inspector a stack's **Masters** button
opens (see [Inspect calibration masters](STACKING_PREVIEWS.md#inspect-calibration-masters)),
with display stretch, zoom and an unchanged FITS download, but no stack
needed. With an editor account, **Clear generated masters**
removes them all while keeping every raw frame and catalog record. It waits
for any active stack preview; stacks build masters again when they need
them.

New frames come in through **Import** in Settings, which scans the
database's configured folders.

## Flat coverage

Open the database's [Calibration page](#browse-the-library) and choose **Flat
coverage** to review the flat batches Director and Target Scheduler report.
Select suspect coverage and choose **Invalidate coverage** with a reason. This
requires an editor account. PSF Guard keeps the image files and calibration
masters.

Director checks replacement requests before its **Director Flats** sequence
instruction and every 30 seconds between calibration images in a running
session. It records the request locally, takes replacement flats when that
setup is next eligible, and reports the result. A stopped plugin receives the
request the next time calibration runs. Flat coverage survives plugin restarts;
an old snapshot cannot restore a batch already voided on the server. Updating
PSF Guard alone does not add this behavior to older Director plugins.

Director uses the current camera angle and camera/filter settings. Its flat
instruction also reads active plans whose light goals are complete, so flats
can run after imaging. It does not allocate work or change whether the rig is
allowed to image.

### Target Scheduler coverage

The NINA plugin sends Target Scheduler's `flathistory` coverage records during
grade pulls and applied reconciles. Open the database's
[Calibration page](#browse-the-library) and choose **Flat coverage**. Filter by target,
source, filter, or status, then select the suspect coverage records and choose
**Invalidate coverage** with a reason. This takes an editor account.

The next plugin grade pull or applied reconcile removes those exact, unchanged
history rows from the source scheduler database and reports the result here.
Preview-only reconcile does not apply invalidations. A full database round trip
is not required. Run this sync before the next Target Scheduler flats action:
an action already in progress has already loaded its coverage. The next action
reads fresh history and can request replacement flats, subject to its current
profile, target, cadence, and light-frame eligibility. Target Scheduler normally
considers lights from the last 45 days; older runs can require manual flats.

Coverage is not a list of flat files. Target Scheduler may record coverage after
reusing an existing flat set, and duplicate coverage can satisfy the same run.
Select every suspect record for the intended run, including duplicates and any
other sessions known to have reused the bad set. PSF Guard does not guess these
relationships from filenames or capture times. Invalidating coverage does not
reject or delete calibration files or masters, and forgetting a calibration
frame does not invalidate scheduler coverage automatically.

Each source database has a plugin-owned origin UUID. Every decision also binds
the original row ID, exact target GUID, and complete source-row fingerprint.
Newly taken flats, changed rows, and reused IDs are preserved; **Changed in
NINA** records require review. Decisions and acknowledgements remain in PSF
Guard, so stale snapshots cannot revive invalid coverage. The plugin keeps its
origin identity outside the scheduler database; moving the database or replacing
that identity starts a new source and does not apply old-source decisions.

## External masters

A master dark, bias, or flat integrated by PixInsight's WBPP, Siril, Seiza, or
another tool imports like any calibration frame; its `IMAGETYP` (`Master
Dark`) or `NCOMBINE` card marks it as a master, and the library shows a
**Master** badge. A master from `seiza master` in Seiza 0.48.1 or earlier
has no `IMAGETYP`; PSF Guard reads its kind from `SEIZAMST`. Such a file is used as a master as-is, never integrated
again. Two things differ from raw frames:

- **Matching is lenient.** WBPP keeps `IMAGETYP`, `EXPTIME`, `INSTRUME`,
  binning, telescope, and focal length, and drops `GAIN`, `OFFSET`, and
  `CCD-TEMP`. A master is therefore held to the rule two calibration frames
  are held to: what both sides record must agree, and a camera name or
  sensor size must still match. Exposure still has to match for a dark. The
  stack report says what the match had to take on trust.
- **Scale is settled on the way in.** WBPP's FITS masters are 32-bit floats
  normalized to 0..1 with no declared bounds. PSF Guard copies the master
  into its cache once, placing such a file on the same 16-bit scale as every
  other frame and marking a flat as already bias- and dark-subtracted. The
  original is never written to; replacing it re-adopts it.

Blank or undefined optional header values, such as `FILTER` in a PixInsight
master bias XISF, are preserved in the cached FITS master. They do not prevent
calibration, and the source file needs no header edits.

**Settings › Processing › Calibration › Matching › External masters** decides
how they take part: use one whenever it matches (the default), only when raw
frames cannot build a master, or never. A rig can choose for itself.

With the default, a flat master shot further from the lights than the
**Flat age limit** is used only when the raw flats cannot build a master.
For example, a night with its own raw flats but no master of its own builds
a master from those flats, rather than taking a master from three weeks
before. The calibration report lists the older master with the reason, such
as `21 days from the light, past the 1-day flat age limit set globally; raw
flats build a master instead`.

A flat master integrated at another gain or offset than the lights, such as
flats and flat darks shot at gain 0 for lights at gain 100, is refused by
default, and the report says so: `gain light=100 master=0; offset light=80
master=0`. **External flat masters at another gain**, in the same panel or
a rig's own settings, lets such a master serve. PSF Guard takes every
external flat master as already dark-subtracted (above), and this setting
relies on that too. Turn it on only when your flat masters' own flat darks
were subtracted before they were normalized, as a `DARKSUB = T` header
records, and when your camera's normalized flat does not change with gain.
Raw flats, darks and bias still match the lights' gain and offset. Turning
it on changes the matching settings a rig's stacks are keyed by, so they
build again.

## Overscan

Some cameras, such as QHY sensors with overscan turned on in N.I.N.A., write
frames larger than their optical area. The extra columns or rows receive no
light. Their level follows the bias of the frame they were read with, so
subtracting it removes bias drift between frames that a master bias cannot.

To use overscan:

1. Open **Settings › Processing › Calibration › Rigs** and open the rig.
2. Under **Overscan**, enter the **Optical area**: the pixels to keep, as a
   FITS section counted from 1, such as `[25:9600,1:6388]`.
3. Enter the **Overscan regions**, one section per line, up to four. Leave
   this empty to trim frames without subtracting a level.
4. Choose the **Overscan level**: **One median per frame**, as PixInsight's
   ImageCalibration measures it, or a median per row or per column, as
   astropy's `subtract_overscan` can, for bias that drifts across the
   readout. A row or column with no overscan pixels uses the frame median.
5. Click **Save overscan**.

The setting applies to every frame from the rig's camera at the rig's frame
size and binning, whatever telescope the frame names. Bias frames and darks
taken without a telescope are trimmed the same way as the lights. A frame of
another size, such as one taken with overscan off, is read whole.

When a rig has no overscan setting, PSF Guard reads a frame's `TRIMSEC` (or
`DATASEC`) and `BIASSEC` headers, if it has them, and uses one median per
frame. Sections that do not fit the frame, or an overscan region over the
optical area, are ignored and logged.

What changes:

- **Masters and stacks.** PSF Guard trims and levels each raw bias, dark,
  flat and light as it reads it, before calibration. Masters are built from
  trimmed frames and keyed by the setting, so changing it builds new
  masters and new stacks the next time a stack runs. Existing masters and
  stacks stay until then.
- **Frame grades and flat groups.** Calibration frames are graded and
  flats are measured on the optical area, with no level subtracted, so
  their measurements match the masters. A new setting measures the flats
  again for flat groups. A calibration frame's grade measurements made
  before the setting are kept.
- **The viewer.** With **Hide overscan in the viewer** on, Grid, Detail
  and Comparison draw only the optical area of the rig's raw frames.
  Overlays, zoom and the pointer readout stay on the frame's own pixel
  grid. A calibrated or registered copy is drawn as it is.
- **What stays.** Quality scans, star detection and plate solving read the
  whole file, so star positions and solves keep the file's coordinates.
  Raw files are never changed. A master from other software is used as it
  is, so it must already be trimmed to the same optical area. A PixInsight
  WBPP run uses its own calibration settings.

## Filters

A frame records a filter's name, such as `R`, and not its maker. Color
calibration needs the maker to predict the colors of stars. Set the filters
once for a rig, and PSF Studio uses them:

1. Open **Settings › Processing › Calibration › Rigs** and open the rig.
2. Under **Filters**, choose the **LRGB filters** and the **Narrowband
   filters**. Leave a set at **Not set** when the rig has none, or its set is
   not listed.
3. Click **Save filters**.

A new picture that PSF Studio opens from this server then starts its **Color
calibration** step with the filters of the rig that took its stacks. This
includes stacks you built before you set the filters. Choosing narrowband
filters also calibrates H-alpha with OIII, SII or both. A picture with
both uses the LRGB filters for its colors and the narrowband filters for its
lines. The two sets may come from two rigs; the calibration uses the first
stack's camera for both. A picture you already have keeps its own choice.

These filters are separate from the AstroBin filter map, which stores the
numbers AstroBin gives filters and not the filters' curves.

Stacks you build after you save also record the filters in their headers, as
`LRGBFILT` and `NBFILT`, so a stack you download and open as a file has them
too. Changing the filters does not build a stack again.

## Files that move

Capture software drops calibration frames where it likes; a filer or a hand
then moves them into the calibration tree, often by copying them and
deleting the originals later. Both ends are supported, and so is the window
in between, when one frame is on disk twice.

Two files hold the same exposure when they agree on:

- the kind;
- the capture time to the second, from the header's `DATE-OBS`, or
  `MJD-OBS` when it has no date text;
- the file name, case aside;
- the rig;
- the capture settings the header records: exposure, gain, offset,
  temperature (within the dark temperature tolerance), filter, binning and
  frame size;
- the file size.

When both files are on disk, their first and last 32 KiB must also be byte
for byte the same. That covers the header and the ends of the pixels, where
two different exposures never share sensor noise, so a different frame that
happens to share a name and second is never taken for a copy.

When one file is gone there is nothing left to compare, and the library's
record decides, but only for a frame whose header gives a capture time. A
row for an undated frame, as many masters are, is never matched to another
file on its record alone. No folder name plays a part.

When an import meets a file that holds an exposure the library already
records at another path:

- If the recorded file is still on disk, the new file is remembered as a
  second copy and no row is added. Later scans skip that copy without
  reading its header while the recorded file is there.
- Once the recorded file is gone, the row learns the new path and keeps its
  identity: its uuid, grade, keep-out or use choice, validity mark, and the
  masters built from it. It takes the new file's header with it.
- A remembered copy whose own file is gone is forgotten at the next import.

At stack time a row whose file has moved is followed by name, and a file is
handed to the integrator once even when two rows point at it.

### Duplicates and their repair

A library imported by an older build can record one exposure more than
once: a row for the drop-folder copy that the filer has since deleted, which
shows as **Missing**, or two rows for two copies that are both still on disk.
A master built while both rows were there may have averaged one exposure
twice.

Tick **Duplicates** among the Calibration page's filters
(`calDupes=true` in the address) to list every exposure recorded more than
once. The view keeps the last check's list and says when it was made
("Checked 12 min ago"). When it opens with no list, or with one made before
the calibration rows changed (a sync, an import, a repair from the command
line), it checks again in the background, behind a person's work, while the
old list stays in view. **Check again** checks at once. The check writes
nothing, so a read-only account may run it. Each group shows its files,
which are missing, and which row a repair keeps. **Rig** and **Type** narrow the list, and the view offers no other
filters. A row whose file is gone only joins a twin that is on disk. A group
whose copies are all on a disk that is not mounted is left alone. When only
some of its copies are, a row on the unmounted disk reads as missing and
merges into a copy on disk; the kept row moves to that copy, and a later
scan moves it back if that copy goes.

**Repair duplicates…** previews the repair: how many rows merge, how many of
them had lost their file, how many were second copies on disk, and which
masters are built again. The repair covers every rig and type in the
library, whatever the filters show. **Apply** then, for each exposure:

- keeps the oldest row, and moves it to a twin's file when its own is gone,
  taking that file's header and fingerprint;
- carries over a grade, the newest keep-out or use choice (a cleared choice
  counts when it is the newest), a validity mark, and a remote upload's
  record, then deletes the other rows;
- remembers second copies still on disk, so scans skip them;
- records each merge, so a sync honours it (below);
- removes every master built from a deleted row or from a kept row that
  moves, and every master built on one of those, so stacks build them again.
  Stacks key on the frames they use, so their previews rebuild too.

A repair does not wait for a stack build. A master a build records while
the repair runs is not recorded if a row it used has gone or moved to
another file, and one recorded before the repair is removed with the
others; the next stack builds it again.

No file is moved or deleted. A second repair finds nothing to do. Repair
needs database management: the desktop app, or a server started with
`--allow-database-management`.

The check and the repair run as jobs, not inside the page's request. Each
shows what it does and how far it has got, on the page and in the header's
job line: "Checking files 812 of 2,140", "Comparing copies", then for a
repair "Merging 37 of 203". **Stop** ends a check at once. It ends a repair
between exposures and rolls it back whole, so nothing is written. Closing
the dialog leaves the job running. When it is done, the page reports what
the repair did.

Apply checks the files again, then applies only if the plan is still the
one previewed. The plan depends on the rows that could be duplicates, on
which of their files are on disk, and on the copies' contents. Grading,
flat measuring, a stack recording a master, or new frames of other
exposures do not change it. When the plan has changed, Apply writes
nothing. It says which exposures were added, dropped or changed, and shows
the new plan to Apply or close.

A catalog is repaired by one process at a time. A repair holds a lock file
beside the catalog (`<catalog>.psf-guard-repair.lock`), so a server and the
command line cannot repair the same catalog at once. The second to start is
refused: another repair of this catalog is running, from the command line
or a server. The file stays when the repair ends. On a file system that
cannot lock files, the repair goes ahead without the lock and logs a
warning.

From the command line, `psf-guard calibration repair-duplicates <db>
--dry-run` prints the same plan without writing. Without `--dry-run` it
applies the plan, holding the lock. Both print their progress and timings
on standard error. A server open on the same catalog sees the change at its
next scan, regrade or restart. For a dry run against a catalog copied from
another machine, `--map-prefix /mnt/share=/Volumes/share` reads the
recorded paths through this machine's mount.

The API:

- `GET /api/db/{db}/calibrations/duplicates` answers at once with the job's
  status. That holds `state` (`idle`, `running`, `done`, `stopped` or
  `failed`), `action`, `stage`, `done` and `total`, the run number, and
  while it runs `priority` and `waiting_for`. It also holds the latest plan
  in `report`, with its `token` and `checked_at`, `stale` when the
  calibration rows have changed since, the last applied repair in
  `repaired`, and `changed` when a repair found the plan moved on.
- `POST …/duplicates/check` starts a check, or joins the one running.
  `?automatic=true` runs it in the background; a person's check joining it
  lifts it.
- `POST …/duplicates/repair` with `{token}` starts a repair.
- `POST …/duplicates/stop` stops the run.

The start routes answer `202` with the status. Starting a run while the
other kind runs answers `409`.

#### Repairs and sync

A pull copies the repair's merge records with the calibration library, by
frame uuid:

- A row a repair here merged is never inserted again from a catalog that
  still holds it. The row it went into keeps the file the repair chose, and
  a later choice made on the merged row at the source arrives on the kept
  row.
- A row the source's repair merged, which this catalog still holds, is
  merged here too, and the masters built from it go.

Only a pull carries the calibration library. The catalog a pull reads from
keeps its own duplicates until it is repaired there. The pull's preview
counts the merged rows it leaves out and the rows it merges.

## Flats that changed while they were shot

Dew or frost drying off the sensor window leaves small spots that fade from
one flat to the next. Every frame has one, so across-frame clipping keeps a
middling copy of each spot, and each light divided by that master gets a
bright bead at every spot wherever the sky is bright. So PSF Guard reads a
freshly built flat master back against its own inputs. Pixels where the
master falls below the smooth response around it by more than 10% are its
features. Only dips count: dew, frost and dust take light away, while a
star in a sky flat adds it and sits on other pixels in each frame, so a
set of tracked sky flats is not mistaken for a drying window. A frame that departs from the master by more than 5% of the local
response at a fifth of those pixels (never fewer than sixteen, never more
than one in two hundred thousand of the sensor) was not looking at the same
window. A dust shadow or a dead cluster is a feature too, but one every
frame shows the same way, and it stays. On a color camera the smooth
response is judged per CFA phase.

- When the frames that disagree are a minority, the master rebuilds from the
  rest and the stack card shows how many were left out.
- When the set as a whole disagrees with itself, the next-nearest flat set
  takes its place and the card shows both.
- When there is no other set, the master serves and the card warns that the
  set was unstable and needs retaking.

The check runs once per build, before the master is published, so nothing
else can pick up a master that is about to be set aside. The master's record
keeps the judgement: a cached master repeats its note, and a set that was
set aside is remembered rather than read again. Flat masters built before
this check rebuild once; bias and dark masters stay as they are. A
judgement made before stars stopped counting is made again the next time
its master is used.

## Flat groups

Dust moves, arrives and leaves between nights. A light divided by flats
from the wrong side of such a change carries the difference as a faint
ghost. So PSF Guard measures how alike each night's flats are, keeps
nights that differ out of one master, and gives every light flats from its
own side of each change.

### Measuring

After each grading pass, a background stage reads every flat session once
more: one night of one rig, filter, focal length, sensor mode and rotator
angle, with at least two flats in use. Two flats make a response as two
make a master; their combination is a mean, noisier than a median of
three or more, and the comparison allows for that. Focal lengths within the rig's
tolerance (1 mm by default) count as one; flats shot through a reducer
are never compared with flats shot without it, and flats that record no
focal length join the rig's only one, or keep to themselves when it has
several. It takes at most 16 flats of a session, bins each to at most
1,024 px on the long side, divides each by its median and keeps the
sigma-clipped median of them: the session's **response**. The measuring
itself is Seiza's (`seiza_calibration::flat_response`). Stars that move
between frames drop out. Stars that sit still, as in tracked sky flats,
are masked when two responses are compared.

Two responses are compared as later ÷ earlier, after the dark-flat or bias
level is taken out. Two numbers come from the ratio, each in percent of
the sky background a light would be left with if it took the other night's
flats:

- **Dust**: the deepest shadow that appeared, left or moved, by the same
  definition the frames' Spots use: compact and irregular dips, and the
  large, shallow disks and donuts of dust further up the train, found by
  their sharp rim. A bright leftover star in a tracked sky flat is not
  dust. Dust both nights hold that moved no further than focus travel
  explains (25 pixels, or 15% of a disk's radius when that is more) is
  drawn, marked within focus travel, and not counted; so is the crescent
  it leaves on its rim. Window dust that arrives in front of a disk both
  nights hold is new dust.
- **Vignetting**: a shadow hanging from an edge or corner that deepened,
  lightened or moved, such as an off-axis guider's prism turned with the
  camera. It is held to the light-pattern limit, as a large, smooth change
  is, and parts groups past it, since the flats really differ; it is named
  as vignetting, never as new dust. A change of vignetting with no dust
  carries no angle range across it.
- **Light pattern**: the largest broad difference, such as a changed
  vignette, after a straight gradient is taken out. Background extraction
  removes a gradient from the stack.

Sessions that could share a master, and each session and the next, are
compared. The numbers are kept in the catalog without limits applied, so a
changed limit regroups at once and reads no pixel.

Measuring is a job of its own, **Measuring flats** in the header's job
line, with the rig and how far it is: `Measuring flats · 12 of 40
sessions`, then the pairs it compares, then the lights it reads.

- **When it runs.** After an import, a sync, an upload, a forget, a
  use/exclude choice or a duplicate repair, for the rigs whose calibration
  frames changed, and only for their sessions that have no current
  measurement. New lights alone ask only whether lights shot during a
  change sit before or after it. A burst of imports or uploads shares one
  pass: it starts 5 seconds after the last, once grading of the new frames
  is done. At start the server picks up only unfinished or stale work, so a
  catalog that is up to date reads no pixel.
- **Unfinished work.** Flats on a share that is away, lights the image
  folders do not show yet, or a catalog busy with another writer leave the
  rig to be tried again: after a minute, then less often, up to every half
  hour.
- **Pause** holds measuring until you choose **Resume**, in the job line or
  on Frames, or until the server restarts. Frames says it is paused. Flats
  that change meanwhile are measured after Resume.
- **Settings.** A changed dust or light-pattern limit regroups from the
  stored numbers at once, without grading again. A rig switched from **By
  time only** to **By measurement** is measured then, and only that rig.
  A rig that groups by time is never measured.
- **Priority.** It uses the background share of the CPU, waits while a
  preview, a stack or other work you started runs, and keeps each result as
  it goes. While **Calibration › Frames** shows one rig's flats, that rig is
  measured first, with workers from the background share; nothing else
  waits for it.

A read-only catalog, or one from an older build, has no place for the
numbers and groups flats by time, as before.

### Response families

The rotator angle a flat records is a good guide but not proof of its
light path. A rotator re-homed or a camera re-seated reads the same angle
for another position, and on some optics flats tens of degrees apart
measure alike. So flats are grouped by what they measure, with the angle
as a starting point:

1. Within one rig, filter, focal length and sensor mode, the recorded
   angles first form **angle clusters**: angles join while the gaps between
   them are no wider than the rig's rotation tolerance, at most 2°. Flats
   at 101.3°, 102.2° and 104.0° are one cluster; flats at 82° and 104° are
   two. A wider match tolerance lets a light reach further for flats; it
   does not make two angles one.
2. Each session is compared with its neighbors in time in every other
   cluster of its filter, as well as within its own.
3. Two clusters join into one **response family** when some pair of their
   sessions shot within one flat session window, or neighbors in time,
   measure alike, and no pair shot within one window measures apart.
   Clusters never measured alike stay apart.
4. Flats that record no angle join the family one of whose neighbors in
   time they measure alike with, when exactly one does and every other
   was measured and is unlike. Alike with none, or with several, they keep
   to themselves at no angle.

A family's **measured angle range** is the recorded angles of its
clusters: `100.1–104.4°`, or `72.6° & 82.2°` for two angles whose flats
measure alike. Frames labels each family by it.

### Groups and changes

Within one response family, sessions join into **groups** in time
order. Two sessions are alike when their dust and light
pattern are both within the limits: 1% dust and 2% light pattern by
default. Each group holds only sessions measured alike with every other
session it was compared with, so a slow drift cannot chain nights that
differ into one master.

Between two groups lies a **split**, a window from the last flat before it
to the first flat after it. Splits of one rig whose windows overlap and
whose shadows sit at the same sensor position are one **change**. Dust on
the camera side turns with the camera, so the same shadow shows in every
filter and every light path: a change seen in two filters, or in two
response families of one filter, applies to every light of the rig. A change seen in one filter, as filter
dust, applies to that filter only. One night unlike the nights either side
of it, which measure alike, as after a hazy dawn, keeps to a group of its
own but is no change: no light is flagged or kept from flats for it.

Two changes stay two. A filter with no flats between two changes splits
once across both. When another filter's flats show a group between them,
with a split on either side, and the long split shows the shadows of
both, the long split dates neither change: it makes no change of its own
and joins neither, though it still counts as one more filter that saw
each. Two changes never collapse into one with a window of a few minutes.
A change whose window is shorter than an hour, one flat run, says so in
Frames: it landed between one twilight's flats, or two changes met
there.

### Which side a light is on

A light stands before or after a change:

1. **By time**, when it was shot outside the change's window.
2. **By its imaging session**, when it was shot inside the window but the
   continuous run of lights it belongs to (one N.I.N.A. profile, no gap of
   three hours) reaches outside it. Only a run of the light's own rig
   counts: another rig imaging the same night says nothing of it.
3. **By its own pixels**, when the whole run lies inside the window. The
   stage takes the median of up to eight of the run's lights, divides it by
   a flat from one side, and fits what is left against the change's map,
   one shadow at a time. Each shadow's fit is weighed against the same fit
   at places around it where nothing changed, clear of the change's other
   shadows, and the shadows are then weighed together. Over a smooth field
   this decides, however far apart the shadows lie. Over a nebula it is
   usually undecided. A session whose lights could not be fitted, as when
   no map spans the change alone, is kept as undecided and read again
   only when the change's map or the flat it divides by changes.
4. Otherwise it is **undetermined**.

### Which family a light takes

First, the response family. The candidates are the families of the
light's filter and sensor mode whose measured angle range lies within 10°
of the light's angle:

- **Its angle** as it recorded it, and as the rotator's **epochs** turn it.
  N.I.N.A. records each light's sky angle, synced from its own plate
  solves, beside the mechanical angle; where PSF Guard has solved the
  light's pixels, that solve gives the sky angle instead. Sky − mechanical
  is constant until the rotator is re-homed or the camera re-seated, so
  each run of lights with one offset is an epoch, and a light compared
  with flats of another epoch is turned by the difference.
- **One candidate**: its flats, when it has flats at the light's recorded
  angle. A header or an epoch alone never hands a light flats at another
  angle.
- **Two or more**: the light's own pixels choose. The measuring job takes
  the sky background of up to eight lights of each imaging session,
  filter, target and angle, and fits it against what tells each pair of
  candidates apart, weighed against the same fit where nothing differs
  (Seiza's `flat_response::choice`). The family the lights follow wins
  when it stands clear of every other. The answer is kept, so choosing
  flats reads no pixel.
  - Pixels that pick the family at the light's recorded angle confirm it.
  - Pixels that pick a family at another angle move the light only when
    something else agrees: the rotator's epochs put the light at that
    family's angle, or the session's lights of another filter, at the
    same angles, moved the same way. Otherwise the light keeps the family
    at its recorded angle and gets a Check.
  - Over a nebula the lights usually cannot tell, and the light keeps the
    family at its recorded angle; the panel says so.
- **None** within 10°, or none at its recorded angle that its pixels
  confirm: flats are matched by angle as before.

Within its family a light takes the flats at its own angle first, then
those within 10° of it, then the rest; the family's far angles serve
where nothing nearer lies on its side of a change. A flat at another
angle serves only when the light's own pixels chose the family, when
its session measured alike with the family's flats at the light's
angle, or when the family's own flats at the two angles measure alike.
That needs pairs compared directly, with two sessions on two nights at
each angle, and no change between the two flats of a pair; a pair
measured apart that it would serve rules it out. It reaches across a
change only when that change is dust on the camera side, which leaves
how flats depend on the angle as it was. A flat served this way must
come from the light's side of every change. The panel shows which
camera angles and pairs of sessions PSF Guard compared. A light whose flats sit at another angle than it recorded is read
at its flats' angle when a stack judges it against its masters, so the
stacker does not refuse the master its family chose.

### Which flats a light takes

A light no change touches takes the nearest flats of its family, as
before. Otherwise, in this order:

1. Its family's flats from its own side of every change.
2. When it has none, its own side's flats at the nearest other angle, if
   this rig's flats measure alike across angles. Angles that measure alike
   are usually one family already; this serves a family never measured
   against the others. Flats of one filter shot
   at two angles within one flat session show how much the angle matters;
   that difference must be within the split limits.
3. Otherwise, when the change is on the camera side, its own angle's flats
   from the other side, carried across the change with the change's map:
   later ÷ earlier, measured from a pair of sessions in the light's
   filter, or another filter when its own has none. Only a pair with no
   other change between them serves, and a light takes one correction at
   most: flats from across two changes are kept as shot, and flagged. The
   corrected master is written beside the original and reused.
4. Otherwise its own angle's flats from the other side, and the light is
   flagged: no flats from before (or after) the change at its angle.

Flats that record no angle serve the angle they were measured at. Flats
whose angle is still unknown are a last resort: a light that records an
angle takes them only when no flat of a known angle matches it, or when
they are the only flats on its side of a change. Grouping by time leaves
both as before, where a missing angle matches any. A light whose flats
change this way takes a new master: its stack's key changes.

An undetermined light keeps the nearest flats and is flagged. The light's
Calibration panel says which of these chose its flats, under **Chosen
by**, with the change and how the light was placed. When its family was
not simply the one at its recorded angle, **Flat family** names it with
its measured angle range and how it was chosen: *chosen by its own
pixels*, *moved by its own pixels* with what confirmed it, *its angles
measure alike*, or *at its recorded angle*, with whether its lights
could not tell or have not been read yet. A move nothing confirmed reads
*check: its lights point to …*. When its flat master
mixes nights, the panel says how alike they measured.

An export, and a WBPP run, place the same flats a stack takes. WBPP
cannot carry flats across a change, so such a light keeps its own
session with the flats as shot and is named in the runner and the export
summary; see [WBPP](WBPP.md#calibration-frames).

### Choosing by hand

The measurements group flats and place lights by default. Where you know
better, your choice wins, and it shows as yours:

- **Split here**, on a member night of a group in Frames › Groups, starts
  a new group at that night even when the nights measure alike. The split
  is a change of its filter, dated at the start of that night (the rig's
  local noon, shown on its clock): lights take
  flats from their own side of it by their time, and no light's pixels are
  read for it. Flats at another angle never reach across it through an
  alike range.
- **Join**, on the edge between two groups in the group list, or **Join
  with next** and **Join with previous** in a group's edges, makes the two
  one group even when they measure apart. Their master pools both, without
  the mixed-flats Check.
- A light's **Calibration** panel offers **Before** and **After** for each
  change it was shot during, or that its flats were chosen around, and
  **Use group** for any group its flats could come from. **Every light of
  its imaging session** applies the choice to the whole run. A side you
  choose counts wherever the light's side matters, so a light shot during a
  change, once on a side, can also take its family's flats at another
  angle through an alike range from that side. A group you choose gives
  its flats at whatever angle they lie, and a stack reads the light at
  theirs. In Images, **Flat side…** on a selection lists the changes the
  selected lights were shot during, with Before, After and Reset for each,
  and says how many of the selection each one sets: a side goes only to
  the lights shot during that change, of its rig and filter. It offers no
  group, since a selection can span filters.

Edges you split or joined are drawn apart from measured ones, *Split by
you* or *Joined by you*, with the measured numbers beside them and
**Reset**. A light's panel lists your choices under **Chosen by you**.

When a split you joined is also a **camera-side change** seen in other
filters, both stand: the flats pool, and the change still decides which
side that filter's lights take. The edge says so; set a light's side to
choose otherwise. A split you made that overlaps a camera-side change is
shown the same way.

A choice is kept by the flats and lights it names, not by row numbers, so
it survives a regroup, a duplicate repair that merges its flat into a twin,
and keeping out a session's first flat. When its flats or its change are gone, or no
longer one family, it is kept and shown as **no longer applied**, with
why, and does nothing until you reset it. Grouping by time keeps choices
and applies none.

Choices change which flats lights take, so masters and stacks rebuild
only where a light's flats changed. A split or join asks the rig's lights
again where a change moved; no flat is measured again and nothing is
regraded. Changing a choice needs an editor's account on a server started
with `--allow-database-management`, or the desktop app; everyone sees
them.

### Flat groups in Frames

Flat groups show where the flats are, in the Calibration page's
**Frames** view, whenever the list can hold flats (**Type** is All or
Flat):

- Each flat session in the list carries its group, such as **Group 3 ·
  09-07 → 09-16, 4 nights**, numbered from the oldest within its filter
  and angle, with a colored band down its row's edge. Neighboring
  groups use distinct neighboring colors. A session too small to measure, or
  not measured yet, shows that status.
- A **split** between two groups of one filter and angle is a line in the
  list above the newest session of the older group. It identifies the filter
  and angle and explains why, with the values and the limits: *the light
  pattern changed by 2.6% (limit 2%)*.
- A **change** on the camera side reaches every filter and angle of the
  rig, so it shows once, as one row above the newest flat shot before it:
  what it is, its depth, the filters and angles it was seen in, and its
  window on the rig's clock ([Nights](#nights)), with a note when the window is narrower
  than one flat run. Its
  splits do not repeat in each filter.
- **Compare**, on a split or a change, opens the ratio of the two
  sessions above the session view: later ÷ earlier, at ±3%, ±1% or
  ±0.5%, with new shadows and departed ones circled. Stars draw at
  neutral gray. **Compare** again, or **Close**, closes it.
- Above the list, a line for each rig in view gives its limits and how
  much its flats depend on the rotator angle, counts the sessions not
  measured, shows `Measuring flats · 12 of 40 sessions` while the job
  measures a rig in view, and ends in
  **Edit limits**. That opens **Settings › Processing › Calibration** on the dust
  limit, or on **Group flats** while the rig groups by time: the rig's
  own value when it sets one, else the global one.
- The chosen flat session's title says which group it is in, its nights
  and flats, and how it measured against the night before.

**Angle** narrows the list to flats shot within 2° of one rotator angle.
Like the other filters, the angle and the two sessions compared live in
the address. A link to the old **Flat groups** tab opens Frames on flats
with the same rig, filter, angle and comparison.

### Browse by group

**Sessions | Groups** at the top of Frames' sidebar lists the flat groups
themselves instead of sessions. It is there whenever the list can hold
flats (**Type** is All or Flat) and the rigs in view have measured groups:
offered only when Type is Flat it would hide from someone browsing All,
where groups already mark the sessions, and offered whenever the list
holds flats it would open on nothing for a rig grouping by time. The
address keeps the choice as `calBrowse=groups`.

The Groups list holds one entry per group, by rig and by family (one
filter at one angle, named from the measured sessions: **G · 3.2°**, with
the night it begins when two families share that name). Groups run newest
first, so the list reads as a timeline, and the split between two
neighbors sits between them with its reason: **Change · new dust 1.6%**,
**Split · pattern 2.6%**. Each entry is marked:

- **Current**: the family's newest group, the one a light shot now takes.
- **Partly measured**: a flat session of its filter and angle within its
  nights (or after them, for the current group) is not measured, or has
  too few flats to measure.
- **Change after**: a change follows it, its own split or a change of the
  whole rig after its newest flats.

↑ and ↓ move between groups, as in Images and Sequence. **Filter** and
**Angle** narrow the list; the other filters are about frames and leave
it alone.

Choosing a group shows it in the main column the way a session is shown:
its name, then its flats in the same image browser, the strip of small
pictures with the chosen one large beside its numbers. The strip holds
every flat of the group's nights, oldest first, and marks where each
night begins with its date and how many flats it contains, in the group's
color. ← and → step from flat to flat across the nights while ↑ and ↓
keep moving between groups; the chosen flat lives in the address as
`calFrame`, beside `calGroup`. Choosing another group starts at its
first flat, and a group none of whose flats the filters keep shows no
frame at all, so Keep out and Forget never reach the last group's.
Switching between Sessions and Groups hands each list back the frame it
last showed. In **Compare with session** the comparison and the zoom hold
as the strip crosses into another night. The strip holds up to 5,000
flats; a longer group says it shows only the first of them. The page's
filters narrow the strip as they narrow a session's frames; a project
scope does not, since a group is the same whoever uses it. Below the
browser:

- **Members**: its nights, oldest first, as cards. A card brings the
  strip to that night's first flat; **Open session** under it opens the
  session in the session list, on the page that holds it, where a filter
  that hides the session gives way, then the project scope.
- **Why they belong together**: the most any two of its nights measured
  apart in dust and light pattern, against the rig's limits, over every
  pair measured; each night against the next and the pairs furthest apart,
  with bars against the limits; and **Edit limits**.
- **Its edges**: the split or change on each side, with **Compare**, the
  same ratio picture as a split in the session list.
- **What it feeds**: the recorded flat masters with sources in it, each
  linking to Masters, and the lights whose flat master it is, by project.
  A light whose master takes flats of two groups counts in both; one
  calibrated with a master from other software counts in none. A
  project's line opens Images on exactly those lights. Lights shot during
  a change whose side is unknown (undetermined), lights given its flats
  from another angle, carried across a change, or from the far side of
  one are counted apart, and the flagged ones (undetermined, or every flat
  from the far side) have a link of their own. The counts come from the
  light headers the calibration check keeps; until it has read them all,
  the page says how many it has not, and how many lights could not be
  read or found. The server works the counts out in the background, never
  in a request: until the first answer the section says it is working
  them out, and while a newer one is worked out it keeps the last counts
  and says **Updating…**, rather than saying the group feeds nothing.

The URL stores the selected group as `calGroup=<key>`. The key uses the first
session by id on the group's oldest night, so links still open the group after
nights join or split. A link can use any session in the group. When a session
contains two flat families, such as flats shot at two gains, each key also
includes a digest of its family's key.

If a session no longer belongs to a group, for example because all its flats
were excluded, the link opens the nearest group its flats would match. PSF
Guard compares rig, filter, gain, frame size, binning and focal length class,
then finds the nearest angle around that night. A Groups link shows
**Loading groups…** until the groups and project scope are ready, so the
session list does not appear briefly during loading.

**Images on one group's lights.** Click a project under **What it feeds** to
open Images with `flatGroup=<db>:<key>`, or `…:flagged` for flagged lights.
The URL also stores the database and project. The grid shows exactly the
lights counted for that group, by id. It excludes other rigs, camera angles
and filters, even on the same nights.

The toolbar shows a **Lights of a flat group ✕** chip and the summary
**Lights of one flat group**. This counts as one Images filter. Click **✕**
or **Clear** to remove it. A value from another database has no effect and
does not count as a filter.

While PSF Guard finds the lights, the grid stays empty and shows
*Finding the group's lights…*. Select all, Accept and Reject cannot affect
lights outside the group. If the group no longer exists, the grid shows
**This flat group no longer exists** and **Show every light**. If the lookup
fails, the grid explains the error and retries with longer waits between attempts.

With a project selected, Groups lists the groups that contain the project's
sessions and their neighbors on either side. Neighbors appear dimmed with
**Neighbour** labels, so you can compare flats across a group boundary. A
group used only to measure a correction map, whose flats none of the project's
lights use, appears dimmed with **Correction map** once every light in the
catalog has been read and none is unreadable. More distant groups stay hidden;
a gap row counts them. ↑ and ↓ move only between the project's own groups.
Click **✕** on the project chip to show the rig's whole library in Groups.

On a wide screen the sidebar sticks beside the frame as the page scrolls
and fits the window; its list scrolls on its own, so a long group detail
below the image never hides the list's foot. On a phone the sidebar
stacks above the group, a short scrolling picker, as the session list
does.

### Settings and checks

Three settings sit under **Settings › Processing › Calibration › Flat groups**, global
or per rig (**Edit limits** in Frames leads there): **Group flats** (by measurement, or by time only as before),
**Dust split** and **Light pattern split**. They
are matching settings: a change rebuilds the masters and stacks whose
flats it changes.

**Flats from across a change** (`check_flats_differ`) raises Check when
a light's flats are all from the other side of a change at its angle and
nothing can stand in, or when the light was shot during a change and
nothing tells which side it is on. **Flats from several nights**
(`check_mixed_flats`) now fires only when a master mixes nights that were
not measured against each other; nights measured alike mix without a word.

### Flat groups API

`GET /api/db/{db}/calibrations/flat-groups` returns each rig's limits,
angle difference, changes, families, groups, splits and unmeasured
sessions. `GET /api/db/{db}/calibrations/flat-groups/ratio?earlier=&later=&stretch=`
answers `202` while the picture is queued and the PNG once it is ready;
`POST /api/db/{db}/calibrations/generation-status` reports on it with
`{"target": "ratio", …}`. In a light's calibration explanation the flat
kind gains `chosen_by`, `basis` and `alike`. Each group carries its `key`.

Choices by hand: each split carries `by_hand` (`split` where the
measurements alone would not split) and `choice` (the recorded split or
join: `agrees`, `conflict` with a camera-side change, `anchor_frame`);
each family lists the measured splits joined into its groups as `joins`,
and each rig the choices that no longer apply as `orphaned`.
`PUT /api/db/{db}/calibrations/flat-groups/overrides` takes `{"choice":
"split", "after_response"}`, `{"choice": "join", "after_response",
"before_response"}` or `{"choice": "reset", "anchor_frame" |
"after_response"}`. `PUT /api/db/{db}/calibrations/flat-choices` takes
`image_ids`, `whole_session`, and `choice` `before` or `after` with
`change_key`, `group` with `group_response`, or `reset` (one change, or
all with no key). `POST …/flat-choices/options {"image_ids"}` lists the
changes those lights were shot during, from the catalog alone. Both
`PUT`s need database management; a light without a GUID cannot keep a
choice. A light's explanation gains `choices` and `choice_options`.

`GET /api/db/{db}/calibrations/flat-groups/use` returns, by group key, the
recorded flat masters with sources in it and the lights whose flat master
it is, by project and by how their flats were chosen, with how many
lights the calibration check has not read yet (`pending`) and how many
could not be read (`unread`). `group=<key>` adds that group's lights by
id (`image_ids`, `flagged_ids`) for the Images filter. No request works
the answer out: one that finds none, or an older one, starts a single
background refresh and gets what is kept, marked `refreshing`, with
`computed` false until the first answer exists. A refresh that fails is
logged, and its `error` is sent with the answer; the same revision is
tried again only after a wait that doubles from 10 seconds to 10
minutes. With `group`, `group_found` says whether the key names a group
now, by its own key or one of its sessions or response keys, and
`group_key` gives that group's key. The refresh matches
lights from the headers the calibration check keeps, on a read-only
connection of its own and a pool sized at background priority that waits
while interactive work runs. The answer is kept until something matching
depends on changes: a frame, its validity mark or whether it is kept out,
the recorded masters, flat grouping's measurements, the settings, any
project's lights or name, or a project's kept headers. Grading the
library again in the background changes none of these unless it keeps a
frame out or lets one back in: the health pass that follows writes a
project's headers again only when they differ, so their stamp stays.
`GET …/calibrations/flat-groups/place?session=` gives the family, night
and angle a flat session's flats would take, measured or not. Each group in `flat-groups` also carries
`widest`: the most any two of its sessions measured apart, and over how
many pairs; `pairs` holds each session against the next and the widest.
`calibrations/sessions?locate=<session>` lists the page holding that
session and says whether the filters keep it (`located`).
`calibrations/frames?group=<key>` lists a flat group's flats, the group
found by its key or one of its sessions or response keys as the page finds
it (none for a key no group answers to), within a project scope when one
is named. They come session by session in night order (`sort=night`), a
flat with no capture time with its session, in pages of up to 5,000. Each
listed frame says whether it can be compared with its session
(`compare`).

`project=<id>` on `calibrations/sessions`, `calibrations/frames`,
`calibrations/masters` and `calibrations/flat-groups` keeps what that
project's lights use (see [Project scope](#project-scope)).
`GET /api/db/{db}/calibrations/project-scope?project=<id>` returns the scope
itself: its sessions, masters and rigs; how many lights were matched, could
not be read, or are still being read (`pending`); its `revision`, which
changes with what it was worked out from; and `refreshing` while a newer one
is on its way.

`psf-guard flat-groups CATALOG --work DIR` measures a catalog on a copy: it
opens the catalog read-only, copies it into `DIR`, writes responses and
comparisons there, and prints the groups, splits, changes and angle
difference. `--images` finds lights for the pixel evidence, `--lights`
says how each light's flats would be chosen, `--map-prefix FROM=TO`
rewrites calibration paths recorded on another machine, and `--report`
writes it all as JSON. It never writes the catalog or a frame.

See the [flat grouping design record](design/flat-grouping.md) for the
metric, keys and the validation on real flats.

## Frame grades

PSF Guard grades every raw bias, dark, dark-flat and flat in the library
against the frames that should agree with it. Seiza measures and judges;
PSF Guard groups the frames and keeps the results in
`psf_guard_calibration_frame_quality`. Each frame gets one of three grades:

- **OK**: nothing crossed a limit.
- **Suspect**: something crossed the first limit. The frame stays in use,
  but the lights its masters serve get a **Check** until someone looks.
- **Poor**: something crossed the second limit. Masters, WBPP exports and
  calibration reports leave the frame out.

A master from other software is not graded.

### What is judged

A frame is judged against its peers:

- **Bias, darks and dark-flats**: every frame that could stand in for it,
  from any night: the same kind, rig and sensor settings (gain, offset,
  readout mode, binning), with a matching exposure and temperature.
- **Flats**: the other flats of its session: the same night, rig, filter,
  rotation, binning and frame size.

| Kind | Check | Suspect | Poor |
|---|---|---|---|
| Bias | level, distance from the set's in noise | 1 | 3 |
| Bias, dark | noise, ratio to its peers | 1.1 | 1.3 |
| Bias, dark | row or column banding, ratio to its noise | 0.25 | 0.5 |
| Dark | level above the quietest peer, in that frame's spread | 2 | 4 |
| Dark | hot pixels, ratio to its peers | 1.5 | 3 |
| Flat | samples clipped | 0.05% | 0.5% |
| Flat | brightest channel, share of full scale | 80% | 92% |
| Flat | dimmest channel, share of full scale (lower is worse) | 10% | 3% |
| Flat | light pattern off the session's | 2% | 5% |
| Flat | clear spots in one frame | 100 | 500 |
| Flat | spots that change across the session | 3 | 20 |

A dark's level is compared with the quietest of its peers, in units of
that frame's pixel spread. Light can only add to a dark, so the quietest
frame is the one to trust, even on a night when most darks caught light. A
rise of fewer than five sample steps is never flagged: 5 ADU in 16-bit
data, or 80 ADU for a 12-bit camera that writes 16-bit files. A session's
darks drift by a few ADU as the sensor settles, so the last darks of a
session may grade Suspect but not Poor. Likewise, a dark's noise is flagged
only when it adds at least one sample step to its peers' median noise.

Darks are compared for noise and hot pixels only with the peers whose
level passed, since light raises both. Those peers can come from other
nights, so the median a dark's noise is compared with can sit below the
Session column in the frame's panel, which shows the other darks of its
own night. A finding gives the number it used, such as `noise 1.52 times
the median of 3.95 among its peers without stray light`. When most of a
night's darks show stray light, that night's Session column is raised by
the light too. Most checks need three or more
peers; a frame with fewer is judged only on what it shows alone, such as
clipping or banding. A flat's level is judged against a 16-bit full scale.
A flat's temperature is never judged: a flat shot warm with the cooler off
can be a good flat.

A spot is a small patch that passes less light than the response around
it. Dust makes spots that sit in every flat of a session at the same depth;
those are left alone. Dew or frost drying off the window makes spots that
fade from one flat to the next; a flat holding many of those is poor. A
spot of four pixels or fewer must clear a threshold raised for the number
of pixels in the frame, so a 26-megapixel flat does not count its own
noise. The large disks, donuts and patches are counted apart, as **large
dust**: they belong to the light path, and the spot limits are not for
them.

The flat grouping pass also finds each session's dust on the stack of its
flats, where noise is about three times lower for ten flats, and counts in
how many of the session's flats each shadow shows. Dust holds still across
flats shot a minute apart; noise does not. It reads no flat to do so: the
stack is the session's kept response, and each flat's own shadows are the
ones its grade measured. A session whose flats are not all graded yet shows
its stack's dust alone until they are. A new bias or dark-flat level, or a
new dust measure, finds the dust again without reading a flat.

### When frames are graded

A background job grades the library: when the server starts, after each
import, after a frame is forgotten, and two minutes after remote uploads of
calibration frames stop arriving. It reads each frame once, on the workers
the background budget allows, and waits while interactive work runs. Later
runs read only new frames, frames whose file changed, and frames an older
version of the checks measured; grading again needs no pixels.
`GET /api/db/{db}/calibrations/quality` reports its progress and how many
frames have each grade.

A file the job cannot read, as on an unmounted share, waits for the next
run. A frame Seiza cannot measure, such as a flat smaller than 32 pixels a
side, is recorded and left ungraded. An ungraded frame stays in use.

### Choosing for yourself

The calibration page shows each graded frame's grade and main reason, such
as **Poor · stray light** or **Suspect · noise**, with the numbers behind
it, and each session counts its frames by grade and those kept out. With an
editor account, each frame offers:

- **Keep out**: leave the frame out of masters and exports whatever its
  grade, as rejecting does for a light. It is offered for every frame,
  including one its grade already keeps out: kept out by hand, it stays out
  if a later grade would let it back in. Unlike **Forget**, the frame stays
  in the library, so a rescan does not bring it back. The frame shows
  **Kept out by hand**.
- **Use anyway**: put a frame the library keeps out back in use. On a
  suspect frame, which is already in use, it says the frame is fine: the
  frame then counts as OK everywhere. It shows **Used anyway** in place of
  its suspect badge, the session counts it as OK, the **Suspect** filter
  leaves it out, and it no longer makes the lights its masters serve worth
  a check. Its masters do not change, since they already took it.
- **Clear**: let the grade decide again.

To keep out many frames at once, such as every flat graded too dim:

1. In the filter bar, choose a **Grade**, a **Reason**, or both. **Reason**
   lists the main findings that graded frames suspect or poor in this
   library, such as **Too dim** or **Stray light**.
2. Above the session list, click **Keep out all**. The button appears for
   an editor once a grade or a reason narrows the list.
3. Confirm the number of frames. PSF Guard keeps out every frame the
   filters show, on every page of sessions, as **Keep out** does for one
   frame. If the library changed and a different number of frames matches
   now, nothing changes and the page explains why.

To move the files of frames you kept out by hand out of the folders other
tools load, run `psf-guard move-rejects --db <slug> --calibration`. Add
`--dry-run` first to list the moves. Each file goes to the reject archive of
its image folder, such as `DARK/REJECT/`, and its frame stays in the library,
kept out. `psf-guard restore-rejects --db <slug> --calibration` brings back
the files of frames you let back in. See
[reject archives](design/reject-archive.md#48-calibration-frames).

The choice survives regrading, rescans and database copies. A frame kept out
counts for nothing in [calibration health](#calibration-health): a suspect
frame kept out no longer makes the lights it would have served worth a
check. Using a poor frame anyway raises no check of its own either. The
spots a set of flats carries into its master are the set's finding, not one
frame's grade, so **Use anyway** on its suspect flats leaves that finding.

### What leaving a frame out does

A frame left out changes the set a master is built from, so the master and
every stack that used it are built again. The stack card lists the frames
left out and why, and so does a light's calibration explanation. A WBPP
export leaves the frame behind, and its dialog counts it.

Grades never stop calibration. If they leave a light with no flat, or with
neither a bias nor a dark, the light is one that
[cannot be calibrated](#lights-that-cannot-be-calibrated): the report lists
it, and a stack goes on without that master, as for any other gap.

### Darks that caught stray light

A dark shot while light reaches the sensor, such as dawn through an open roof
or a cap left off, carries the right exposure, gain, offset and temperature, so
header matching accepts it. Only the pixels give it away: the whole frame sits
above the bias, usually more with each frame as the sky brightens, and the
extra light follows the optics' vignetting. On one rig a 300 s set read 504,
504, 505, 588, 774 and 1,172 ADU against a 503 ADU bias. Across-frame clipping
drops the worst frame but keeps the milder ones, and subtracting that master
pushes every light's sky below zero and carves a bowl that later shows as
colored corners.

The dark check catches this. A dark more than four pixel spreads above the
quietest frame that could stand in for it, and at least five sample steps
above it, is poor, with the reason **stray light**. Peers come from every
night, so a morning whose darks all leaked is still caught by a clean set
from another night. A lone frame with
nothing to compare against stays in use. The frame panel gives each measured
dark's and dark-flat's level and spread in ADU beside its session's. The
verdict also goes into the frame's `stray_light`
column, which older PSF Guard builds read. While some dark in a master's set
has no grade yet, master building checks its own inputs, which catches a
dark the job has not reached yet: it leaves out a dark above the quietest
of them by more than the rig's Poor limit for **Dark stray light**. Once
every dark in the set
is graded or chosen, it leaves the grades to decide, so **Use anyway** puts a
dark back into its master. A master's record lists only the frames it
combined.

## Upgrades and backups

PSF Guard keeps its own tables inside the scheduler catalog and upgrades them
in place when a newer build opens the catalog. Before any upgrade that changes
the file, it takes a consistent copy beside it with SQLite's `VACUUM INTO`:

```
scheduler.sqlite.psf-guard-backup-v4-20260902-031500.sqlite
```

The name carries the schema the catalog had and the UTC time. The three newest
backups of a catalog are kept; older ones are removed as new ones arrive. If
the copy cannot be written (disk full, folder read-only), the upgrade does not
run, the catalog stays readable at its old schema, and the log gives the path
to clear. An upgrade never reads frame files; anything that needs them, such
as recording readout-mode names, runs after the server is up.

## Safe matching

PSF Guard only uses candidates that agree with every known hard setting:

| Master | Required match |
|---|---|
| Bias | camera, dimensions, channels, binning, gain, offset, readout mode, Bayer layout |
| Dark | bias fields, exposure within 0.05 seconds, temperature within 3 C, shot within the dark reach of the light |
| Dark-flat | flat sensor settings, exposure, and temperature |
| Flat | bias fields, filter, telescope, focal length within 1 mm, and rotator angle within 2° |

The temperature, dark reach, focal length and angle are the defaults; see
[Tune the checks](#tune-the-checks) to change them for every rig or one.

If the light records a hard setting and a candidate omits it, that candidate
does not match. If the light itself omits a setting, PSF Guard cannot use that
field as a gate. The readout mode counts whichever way the camera driver
spelled it: N.I.N.A. writes a name such as `Extend Fullwell 2CMS` rather than
a number, and PSF Guard keeps that name and compares it case-insensitively,
so a High Gain dark never serves an Extend Fullwell light. The name is the
one setting where a candidate that recorded nothing is still accepted: it is
a label the capture software chose, and frames from software that writes a
number or nothing would otherwise stop matching lights that record a mode.
Two frames that both record a mode must agree, and a master never mixes two
names. For a library built before names were kept, the server reads them off
the frames' headers after it has started, in the background and in chunks,
logging its progress; a frame whose file is unreachable is tried again at the
next start and matches as it did before until then. A match still needs a positive camera-name or sensor-size
identity; wholly unknown sensors never match. It sorts safe candidates by
distance from the light's capture time and uses at most 64 frames per master.

The frames feeding one master must also cohere with each other, which the
build enforces after selection so per-light selections stay identical across
a stack group: candidates cluster by sensor temperature (within 1 °C, the
same gate the stacker itself enforces), and flats also cluster into one
session (within a day of each other — dust moves between sessions). The
nearest cluster with enough frames builds the master, so a stray single flat
near the lights cannot orphan a complete session from a week earlier.

Darks keep for months, so a dark master can pool several nights, nearest
first. Three settings under **Settings › Processing › Calibration › Dark masters** shape
it:

- **Maximum time difference for darks** (default 183 days): darks outside this
  time range do not match the light. A dark marked to serve only lights before or after it
  follows its mark instead, however old.
- **Minimum darks for a single-night master** (default 10 darks): when the
  nearest night has this many matching darks, the master uses that night
  alone. Otherwise, PSF Guard combines nights within the allowed time range.
- **Dark selection preference** (default *Complete set first*): the nearest temperature
  cluster with a complete night's worth of darks builds the master, and a
  nearer, shorter cluster builds it only when no cluster is complete. Darks
  match a light within 3 °C but cluster within 1 °C, so two warm darks shot
  the night after the lights could otherwise beat eighty at the set point a
  week later; a two-frame master puts its own read noise into every light,
  and the stack shows it as row banding. *Nearest set* keeps the older rule:
  the nearest cluster of two or more, however short. Bias masters follow the
  same choice, with the same count for a complete set. A WBPP export places
  the same frames, so WBPP builds the same masters.

### Validity boundaries

Nearest-in-time is the right default, but it cannot know about a dust
cleaning, a re-spaced imaging train, or any other change that makes older
calibration wrong for newer lights. When nights lack their own frames, mark
the boundary yourself on the [Calibration page](#browse-the-library): a
session's header marks every frame of the session, and the frame panel one
frame. A rig's nights split at its local noon ([Nights](#nights)), so dusk
and dawn flats share the date of the night between them, as N.I.N.A.'s
`DATEMINUS12` folders do. The coverage report and export folders use the
same nights. The session header can also **Forget session**,
removing its records (and dependent masters) in one step without touching
the FITS files. Mark frames usable **After only** (a set shot right after
the change) or **Before only** (the final set shot before it). Marked frames
carry a badge, and matching never selects them across their boundary, in
either direction, for any kind. **Both** clears the boundary. A light captured exactly at the boundary
instant matches either way, and a frame with no recorded capture time
cannot be judged and keeps matching — the same rule as any unrecorded
setting. Marks survive folder re-scans, sync to other catalogs with the
rest of the library, and immediately change which masters the next stack
selects.

A stack group whose lights need different master sets — a multi-night
target with per-night flats, or a library large enough that the selection
horizon moves — partitions into calibration sessions. Each light calibrates
with its own session's masters; the stack swaps masters between sessions as
it integrates. The stack card reports the session count, the resume
checkpoint and source-frame search compare the composed per-session
identity, and the search reuses each session's recorded fitted pedestal
rather than fitting its own from the searched subset.

A flat needs the light's pedestal removed before division: dividing a flat
into a light that still carries its pedestal amplifies that pedestal at the
vignetted edges, inverting the vignette into bright edges. With a bias or
dark master present, that master removes the pedestal. With a flats-only
library, PSF Guard fits the pedestal from the lights themselves: the
background is `sky × flat response + pedestal`, so a robust per-tile line
fit against the normalized flat recovers the pedestal as the intercept.
When the fit passes its guardrails — mono frames, enough vignette to give
the fit a lever arm, agreement across sampled lights, and consistency with
the camera's recorded offset for known camera families (ZWO records its
offset in 10 ADU steps) — the stack subtracts the estimate and applies the
flat, the warning states the fitted value, and the masters signature records
it. When any guardrail fails, the stack proceeds without the flat and the
warning says to import bias or dark frames; the built flat master stays
cached and applies as soon as they arrive. The stack panel's **Calibration**
control can override this: **Force on** applies every master that can be
built, including a lone flat with no pedestal estimate — the warning then
says what to expect — and **Off** stacks the raw frames with no matching at
all.

A flat master also gets a spatial defect pass after integration: a hot or
dead sensor pixel repeats identically in every flat, so the across-frame
clipping keeps it by construction, and it would divide a fixed-pattern
artifact into every light. Samples far outside their same-plane
neighborhood are replaced with the neighborhood median; the flat's true
response is smooth at pixel scale, so dust shadows and vignette structure
are untouched. Dark and dark-flat masters keep their hot pixels — they are
what subtracts them from the frames they calibrate.

The defect pass removes pixel-scale impulses, not star images. For sky flats,
let the sky drift or dither between exposures. Flat integration subtracts the
available bias/dark calibration, normalizes each exposure to its median
brightness, then clips each pixel's samples around their temporal median.
Its sigma estimate comes from the median absolute deviation (MAD), which is
less sensitive to star-contaminated samples than a mean/variance estimate.
The retained samples are averaged, preserving the fixed dust shadows and
vignette that the flat is meant to measure.

Without star masking, rejection needs at least three flats; two are only
averaged. Use enough well-separated sky flats that most samples at each pixel
are free of stars.
A star that stays on the same pixels, or contaminates half or more of the
samples there, cannot reliably be distinguished from the sensor response.
Keeping that contaminated majority can even strengthen its imprint compared
with an ordinary average. A clean majority is necessary, not a guarantee of
complete removal: with few inputs, noise and faint star wings can still leave
residuals below the clipping threshold. Move stars clear of their full footprint
between enough exposures and inspect the resulting master, especially around
saturated stars.
The spatial defect pass cannot remove a broad star image that survives this
combine. When no dark master
exists anywhere in a stack's plan, the stack instead runs the same impulse
filter over each calibrated light, and the card says so.

### Native sky-flat masks

Enable **Mask stars in flats** under
**Settings → Processing → Calibration → Flat masters** to exclude detected stars
before flat integration. The setting is off by default, applies to every
database on this server, and persists through a restart. It needs no
StarXTerminator or other external tool. Imported masters
are used unchanged; this option only affects masters built from raw flats.

The native detector analyzes each input, expands stellar footprints to include
halos, and adds masks around multi-pixel clipped cores when the raw encoding
or headers establish a clipping ceiling. The original sensor samples are not
resampled, smoothed, or filled. Integration excludes the masks, then applies
median/MAD clipping to the remaining samples. Two remaining samples are
averaged without clipping. This can recover a pixel from a minority of usable
exposures rather than accepting the star-contaminated majority.

Every output sample must retain at least two input measurements. Otherwise
the flat build fails with coverage counts and is not published or applied.
The stack can continue without that flat, with the reason shown in its
calibration warning. Successful masters record masked-sample counts and
retained coverage in their FITS headers, catalog statistics, and build logs.
Coverage of only two retained exposures also appears in the stack warning,
including when the master is reused from cache.

Coverage means unmasked retained measurements, not certified artifact-free
pixels. Faint halos can escape detection, and the mask does not reconstruct
response hidden by a star in every exposure. Isolated detector impulses stay
under the existing defect-suppression policy instead of growing star-sized
masks; the statistics distinguish unmasked clipped impulses and inputs whose
clipping ceiling is unknown. Inspect the master and capture enough separated
flats to measure the whole sensor response.

Masked and unmasked masters have separate cache identities. Changing the
setting affects new stack requests; a queued or running stack keeps the value
captured with its cache key.

A master that fails to build does not fail the stack. The frames integrate
without that master, and the stack card's calibration warning says which
master was skipped and why. A master whose input master failed —
a flat whose bias did not build — is skipped rather than built without it,
because a flat normalized with the bias pedestal still in it would miscorrect
every light. Resume checkpoints and source-frame searches compare the masters
actually applied, not just the selection, so a build that fails or recovers
between runs forces a clean rebuild instead of mixing calibrations.

## Project coverage report

Each project card on the Library has a **Calibration** action that reports
how the library covers that project's lights (its **Browse calibration**
button opens the [Calibration page](#browse-the-library) for the project's
database): per kind, how many frames
match and which capture sessions they span; and per imaging night and
filter, the flat session a master would build from, its distance from the
lights, and whether the night has its own flats. The dark column gives what
one dark master would use: its frames, the nights they span and the nearest
night's distance; hover for every matching dark within reach. A night with
no flat shows the nearest flat refused only for its rotator angle, how far
off it is and the limit, which is the usual cause when a rotator moved.
External masters for the lights' camera, sensor size and (for
flats) filter are listed under the night: used, matching but not used under
the external-master setting, or not used with the readings that disagree,
such as `rotation light=92.6deg master=94.7deg`. When a stack would use an
external flat master, the night's flat date and age come from that master.
A night without same-night flats also lists up to three groups of nearer raw
flats that it does not use, with the reason, such as
`5 flats from 2025-12-06 · not used: rotation light=92.6deg flat=94.7deg` or
`1 flat from 2025-12-06 · not used: no other flat within 24 h (a master needs 2)`.
One representative light
per night and filter is matched exactly as a stack build would match it, so
the report describes what WOULD apply, not just what files exist. Warnings
call out kinds with no matches, nights without same-night flats, and flats
more than a month from their lights.

The report leaves rejected lights out, since no stack uses them, so a night
you rejected for cloud does not show up as lacking flats. When the project
has rejected lights, **Include N rejected lights** adds them back.

### Lights that cannot be calibrated

A light cannot be calibrated properly when:

- no flat matches it, though the library holds flats for its sensor (for
  example, every flat for its filter was shot at another rotator angle);
- neither a bias nor a dark matches it, though the library holds either; or
- the flats that match were shot further from it than the **Flat age limit**
  (**Settings › Processing › Calibration › Light checks**, default 60 days; 0 lifts it).

The **Flat age limit** and **Flat age warning** measure the elapsed time to
the nearest flat that will contribute to the light's master. A 1-day limit
includes flats exactly 24 hours before or after the light. Combining those
flats with older frames does not make their coverage stale. A nearby flat
that cannot join the master does not provide coverage. Mixed nights still
have their separate check.

Each of the three is a check that can be made advisory or turned off,
for every rig or one (see [Tune the checks](#tune-the-checks)); only a gap
whose check flags it makes a light one that cannot be calibrated.

Each rule applies only where the library could have filled the gap, so a rig
that never shoots flats, or never shoots darks, is not affected. The report
lists each night whose lights cannot be calibrated. **Check lights**, at the
foot of the report, reads every light of the project that is not already
rejected and lists those that cannot be calibrated, by night, filter and
reason. **Reject N lights** then sets them Rejected with the reason, so
Target Scheduler shoots them again. It refuses, and asks for a new check,
when the list changed after it was shown.

Stacks keep such lights unless **Settings › Processing › Calibration › Stacks and exports ›
Leave out lights that can't be calibrated** is on. With it on, and calibration
on or automatic, stack previews leave them out, so they never mix with properly
calibrated frames: the stack card counts them under **can't calibrate** and
each frame's decision gives the reason. Every export leaves the same lights
out, and says how many and why: both export layouts, WBPP runs, the CLI, and
the AstroBin acquisition export (see [Export](#export)).

### Calibration health

PSF Guard also judges how well the library calibrates each project, so the
Library can flag the projects worth a look without anyone opening a report.
Every light that is not rejected is read and matched as a stack would match
it, and what it would get is judged on two levels.

**Poor**: the light cannot be calibrated properly.

- Nothing in the library matches its camera and settings, though the
  library holds frames for other cameras. A camera that has never had
  calibration frames shows here; the rules above say nothing about it.
- One of the rules above: no flat, or no bias or dark, or flats past the age
  limit.
- Its dark master would use fewer than five frames, or its bias master
  would, when no dark serves it. A short set puts its own noise into every
  light.
- Its flats carry changing spots into their master: spots that come and go
  across the set, such as drying dew, sit in most of its frames.

**Check**: worth a look; the light still calibrates.

- Its flats were shot more than 30 days from it.
- Its flat master takes flats from nights not measured against each other
  (see [Flat groups](#flat-groups)).
- Its flats are from across a measured change, such as new dust, with
  nothing to stand in, or it was shot during the change and nothing tells
  which side it is on.
- Its masters use frames graded suspect that no one chose to use anyway.
- Frames kept out by hand leave its bias, darks or flats under five frames.
- Its bias master would use fewer than five frames while a dark serves it,
  or a few changing spots sit in most of its flats.

The thirty days, the five frames and the spot limits are defaults, and each
finding comes from a check that can be made advisory (Check at most) or
turned off; see [Tune the checks](#tune-the-checks).

A light takes its worst finding, and a project its worst light. The Library
shows a **🧪 Poor** or **🧪 Check** pill after the grading and date pills,
on the compact row and the card; it opens the Calibration report, whose
**Quality** section lists each finding with its lights by night and filter.
**Show › Calibration issues** narrows the Library to those projects.

The image views mark the same lights. In Images, Sequence and a mosaic's
sequence, a **🧪** chip under the score chips is red on a Poor light and
yellow on one to check; hover it for its findings, or click it to open the
light on its **Calibration** panel. The chip has its own toggle beside the
🌙 and layers toggles, and in **Settings → Review → Grading & display**.

An image's detail view has a **Calibration** panel. It lists the light's
findings in words, worst first, as the library stands now, and for bias,
darks, dark flats and flats the frames each master would take: how many,
from which nights and at what sensor temperatures, the suspect frames it
takes, the frames kept out and why, the frames that match but lose to a
nearer set, and the frames refused with the reading that disagrees. Each
night opens those frames on the Calibration page. Choosing a finding picks
out the frames behind it, such as the two nights of a mixed flat master or
the three darks of a thin one, and folds the kinds it is not about; **Show
every kind** opens them all. The choice is kept in the address
(`calibFocus`), so it stays chosen from image to image and in a shared
link. Opened from the chip, or from Images filtered by a finding, the
panel comes into view with that finding chosen.

The panel folds like the others beside the image. It opens on its own for
a light the background check marked Poor or Check, and stays folded for one
with no finding, with "no findings" on its title line; the mark decides this,
so a folded panel asks the server for nothing until you open it. Opening or
folding it by hand makes that the rule for every light, kept in this browser.
Coming from the chip or from Images filtered by calibration opens it either
way; folding it then keeps it folded until you follow another chip or
filter.

Images has a **Calibration** filter: **Poor**, **Check**, or both. Sequence
adds **Poor calibration** to **Select**, so the lights can go straight to
**Review rejection**. In the Calibration report, each Quality finding, each
night that can't be calibrated, and each line of **Check lights** opens
those lights in Images, filtered to that finding and its filters.

Reading every light takes time, so this runs in the background, never on a
request: after each grading pass (which follows the server start, imports,
syncs, forgets and remote uploads), when a light's grade changes, and when a
frame is kept out or used anyway, a validity mark changes, or the
calibration settings change. A directory refresh and a change of image
folders start one too, since a light's file may have turned up or moved.
When the Library or an image view finds a result that no longer holds, as
after N.I.N.A. writes new lights or the CLI regrades some, it asks for one:
at most every two minutes per database, not while grading runs (grading asks
for one when it ends), and not for fifteen minutes after a pass failed.
It uses the background worker share and waits while interactive work runs;
a server that stops ends it between lights.

The results are kept below the database's cache folder, each filed under a
key of the library and its grades, the project's lights, the calibration
settings and the rules, and beside it where the project's lights were found
in the image folders. A project is read again only when one of those
changed, and then only the lights whose file changed are read: each light's
header is kept, with its file's size and modification time, from the last
read. Accepting a light, or setting it back to pending, changes no key;
rejecting one does. Until a project is read again, a result that no longer
holds shows no pill. The image views keep showing its marks, so rejecting
lights does not clear the rest until the pass ends; Sequence holds back
**Poor calibration** in **Select** until then.

## Tune the checks

Every limit on this page that decides which frames calibrate a light, what
the light checks flag, and where a calibration frame grades suspect or poor
is a setting under **Settings › Processing › Calibration**. The defaults are the limits
PSF Guard used before these settings existed, so a library nobody tunes
behaves exactly as it did. A rig whose workflow is sound but unusual, such
as one that shoots sky flats or cannot cap for darks, need not be flagged
for it.

### Where a value comes from

1. The light's rig, when **Settings › Processing › Calibration › Rigs** sets the value
   for that rig.
2. Otherwise the server's value, set in the same tab above the rigs.
3. Otherwise the default.

A rig is the calibration library's rig (see [Rig identity](#rig-identity)):
its telescope, camera, frame size and binning. Its key is a hash of those,
so one rig has one key in every catalog and its values follow it from
database to database. The header text is taken as written, lower-cased but
not trimmed, so a renamed N.I.N.A. profile or a stray space in `TELESCOP` or
`INSTRUME` makes another rig, which starts with no values of its own. A light's rig is read off its own header; a
calibration frame is graded by its own rig's limits. The **Rigs** list
shows every rig an open catalog records, with its databases and frame
count; a rig opened from a light's Calibration panel shows even when no
catalog lists it. Each row says whether a value is the rig's own or what
it inherits and from where; **Override global setting** sets or clears one, and
**Use global settings for all fields** clears them all.

**Start from** fills a rig's form with a preset to review before saving:

| Preset | Sets |
|---|---|
| Sky flats | flat session 72 h, flats from several nights off, flat light pattern suspect 5% and poor 10%, flat too dim suspect 5% and poor 2% |
| Dark library | dark reach 730 days, no matching bias or dark advisory |
| No darks | use darks off |

### What a change rebuilds

- **Matching** settings change which frames a light's masters take.
  Masters are content-addressed by their frames, so a changed set is a new
  master. A stack's key takes the matching settings that differ from their
  defaults, so a setting that changes only which matching darks or flats a
  master keeps, such as the complete night or the flat session, still
  builds the stack again; a stack nobody tuned keeps its key. The dark
  temperature, flat rotation and flat focal length tolerances also decide
  which frames are graded against each other, so changing one grades the
  frames again too.
  When a stack calibrates a light it checks the masters against the light
  with the same tolerances, so a flat or dark matched by a wider one is
  used, not refused.
- WBPP exports and runs match the same way when they are planned, so one
  planned after a change takes the new frames (see [Export](#export)).
- **Light checks** change only what is flagged. The health pass judges the
  lights again from the headers it kept; nothing is rebuilt and no pixel is
  read.
- **Frame grades** run grading again on the stored measurements, without
  reading pixels. A frame that turns poor leaves its masters, which then
  build again; one that stops being poor comes back.

### Light checks

Each light check is **Flag**, **Check only** or **Off**:

- **Flag** raises the finding at its own level: Poor where the light cannot
  be calibrated properly, Check where it is worth a look.
- **Check only** shows the finding as Check. It never makes a light one
  that cannot be calibrated, so stacks keep it, **Check lights** does not
  list it, and the Library's pill reads Check at most.
- **Off** does not flag it. The light's Calibration panel still lists it
  under **Not flagged**, with who turned it off.

The panel also says whose settings checked the light (the global ones or
its rig's own), lists every limit that differs from its default with
where it came from, and words each refusal with the limit it crossed:
`dark is 3.2 °C warmer than the light (limit 2 °C, set for Askar 120 ·
ASI2600MM)`. An editor can open the rig's settings from there.

### Settings

| Key | Setting | Default | Range | Changes |
|---|---|---|---|---|
| `rotation_tolerance_deg` | Flat rotation | 2° | 0–180 | matching |
| `focal_length_tolerance_mm` | Flat focal length | 1 mm | 0–100 | matching |
| `dark_temperature_tolerance_c` | Dark temperature (darks and dark flats) | 3 °C | 0–20 | matching |
| `flat_session_hours` | Flat session: how far apart one master's flats may be | 24 h | 1–720 | matching |
| `use_darks` | Use darks | on | on, off | matching |
| `external_masters` | External masters | use whenever one matches | prefer, fallback, ignore | matching |
| `night_zone` | Rig's time zone: where a rig's nights split ([Nights](#nights)) | automatic | `auto`, or a UTC offset in hours from `-12` to `14` (`-9.5`, `5.75` and the other half and quarter hours zones keep) | frame grades and flat measuring |
| `light_nights` | Nights end: where Images, Sequence and the calibration reports split a rig's lights ([Dates are nights](SCREENING.md#dates-are-nights)) | `rig` | `rig` (At each rig's noon, as above) or `catalog` (Same time for all rigs: the catalog's daytime gap when nothing is shot); a view can show the other from its View panel | the light checks, on their kept headers |
| `dark_reach_days` | Maximum time difference for darks | 183 days | 1–3650 | matching |
| `complete_dark_frames` | Minimum darks for a single-night master | 10 darks | 2–64 | matching |
| `dark_choice` | Dark selection preference | complete set first | complete, nearest | matching |
| `flat_grouping` | Group flats | by measurement | measured, time | matching |
| `flat_split_dust_pct` | Dust split | 1% | 0.1–10% | matching |
| `flat_split_pattern_pct` | Light pattern split | 2% | 0.2–20% | matching |
| `flat_max_age_days` | Flat age limit | 60 days | 0 (no limit)–3650 | light checks |
| `flat_check_age_days` | Flat age warning | 30 days | 0 (off)–3650 | light checks |
| `thin_master_frames` | Minimum frames in bias and dark masters | 5 frames | 2–64 | light checks |
| `check_no_library` | No frames for its camera | flag (Poor) | flag, advisory, off | light checks |
| `check_no_flat` | No matching flat | flag (Poor) | flag, advisory, off | light checks |
| `check_no_bias_or_dark` | No matching bias or dark | flag (Poor) | flag, advisory, off | light checks |
| `check_stale_flats` | Flats past the age limit | flag (Poor) | flag, advisory, off | light checks |
| `check_thin_dark` | Dark master has too few frames | flag (Poor) | flag, advisory, off | light checks |
| `check_thin_bias` | Bias master has too few frames | flag (Poor without a dark, Check with one) | flag, advisory, off | light checks |
| `check_flat_spots` | Changing spots in flats | flag (as the spot limits grade them) | flag, advisory, off | light checks |
| `check_old_flats` | Old flats | flag (Check) | flag, off | light checks |
| `check_mixed_flats` | Flats from several nights not measured against each other | flag (Check) | flag, off | light checks |
| `check_flats_differ` | Flats from across a change | flag (Check) | flag, off | light checks |
| `check_suspect_frames` | Suspect frames in calibration masters | flag (Check) | flag, off | light checks |
| `check_short_after_keep_out` | Too few frames after manual exclusions | flag (Check) | flag, off | light checks |
| `grade_bias_level` | Bias level, in the set's noise | suspect 1, poor 3 | 0–1000 | frame grades |
| `grade_bias_noise` | Bias noise, ratio to its set | 1.1, 1.3 | 0–100 | frame grades |
| `grade_bias_banding` | Bias banding, ratio to its noise | 0.25, 0.5 | 0–100 | frame grades |
| `grade_dark_level` | Dark stray light, in the quietest dark's spread | 2, 4 | 0–1000 | frame grades and masters |
| `grade_dark_noise` | Dark noise, ratio to its peers | 1.1, 1.3 | 0–100 | frame grades |
| `grade_dark_hot_pixels` | Dark hot pixels, ratio to its peers | 1.5, 3 | 0–1000 | frame grades |
| `grade_dark_banding` | Dark banding, ratio to its noise | 0.25, 0.5 | 0–100 | frame grades |
| `grade_flat_clipped` | Flat clipping | 0.05%, 0.5% | 0–100% | frame grades |
| `grade_flat_bright` | Flat too bright | 80%, 92% | 0–100% | frame grades |
| `grade_flat_dim` | Flat too dim (lower is worse) | 10%, 3% | 0–100% | frame grades |
| `grade_flat_illumination` | Flat light pattern | 2%, 5% | 0–100% | frame grades |
| `grade_flat_spots` | Flat spots | 100, 500 | 0–100000 | frame grades |
| `grade_flat_changing_spots` | Flat changing spots | 3, 20 | 0–100000 | frame grades |
| `grade_flat_carried_spots` | Carried flat spots | 1, 10 | 0–100000 | frame grades and the changing-spots check |

A grade limit left empty is never reached. **Mask stars in flats** and
**Leave out lights that can't be calibrated** stay server-wide.

### What stays fixed

Some limits are the stacker's, and loosening them would only hand it frames
it refuses:

- A dark of another exposure than its light (beyond 0.05 s or 0.1% of the
  longer) is refused when the stack calibrates.
- The frames of one master are compared with its first: within 1 °C, and a
  flat within 2° and 1 mm. A wider flat tolerance lets a light take flats
  further off, but one master's flats still agree with each other that
  closely.
- Camera, frame size, binning, gain, offset, readout mode, Bayer layout,
  filter and telescope must agree; they are identity, not tolerance.
- The integrator's own stray-light screen, which applies only while some
  dark of a master is not graded yet, uses its default limit.
- The **Masters** tab's **Too few frames** badge and changing-spots note describe the
  master itself, which may serve lights of several rigs, so they keep the
  defaults.

### API

`GET /api/settings/calibration` returns every setting's range and default
(`fields`), the server's values (`rules`) and each rig with its own values
(`rigs`). `PUT /api/settings/calibration` takes `rules` by key: a key left
out keeps its value and `null` restores the default.
`PUT /api/settings/calibration/rigs/{rig_uuid}` replaces a rig's own values
(`{"name": …, "rules": {…}}`), and `DELETE` on the same path lets it
inherit everything. Viewers read; changing takes an editor account. Every
value is checked against its setting: an unknown key, a value of the wrong
kind, out of range, or a grade whose suspect limit comes after its poor one
is refused, naming the setting.

The registry keeps the values in its `calibration` block, the server's
beside the keys older builds read and each rig's under `rigs`. At most 256
rigs can have values of their own. A setting goes into force only once the
registry is saved, so a save that fails changes nothing.

An older build reads the keys it knows. If it saves the registry, it drops
`rigs` and every key it does not know, so after a downgrade the rigs' values
and the new global ones must be set again.

## Stack previews

Stack previews build masters on demand with `seiza-stacking`. Each master needs
at least two inputs. Bias and dark masters use a two-pass, leave-one-out
sigma-clipped mean. Flat masters use median/MAD clipping after per-frame
calibration and normalization. Both use 3-sigma low and high thresholds;
two-frame sets skip rejection. The master FITS records the method in `REJMETH`,
the clipping thresholds, source count, and rejected-sample counts. Build logs
and catalog statistics also record the method and counts.

Flat integration decodes each source once and uses temporary disk storage for
the normalized samples, then combines bounded tiles. This keeps the tile
memory bounded as the number of flats grows. Scratch files live in the
database's calibration-master cache directory and are removed when the build
finishes or fails. Allow roughly 16 GB of free space for 64 mono 61-megapixel
flats, or three times that for already-RGB inputs. Raw source files are never
modified. If scratch storage fails, the stack reports the failed master and
continues without that calibration; it does not silently disable clipping.

Generated masters live below:

```text
<cache>/<database>/calibration-masters/
```

The master filename is content-addressed by the source-frame UUIDs, current
file fingerprints, input master UUIDs, algorithm version, flat star-masking
mode, and master-cache version. A changed bias therefore invalidates dark and
flat masters that used it; a changed dark-flat invalidates its flat master.
A later stack reuses a valid file. The database records its source set, input masters, and Seiza
version.

Since a new build version, a new upstream master or another masking mode
writes a new file from the same frames, old masters stay behind. Once an
hour, while no stack build runs, PSF Guard removes from the master folder:

- half-written files a stopped build left (`*.fits.tmp-*`), a day old;
- masters a newer master built from exactly the same frames replaced, once
  unused for a day and absent from every stack index and job manifest. Masters
  from other frames, such as another night's flats or another gain's darks,
  never count as replacements.

When the master folder's volume is over its disk limit and removing masters
can bring it back under, masters unused for a week may go too, least recently
used first (see [Disk use](STACKING_PREVIEWS.md#disk-use)). Never removed: a
master the catalog does not record or whose source frames are no longer on
disk, since neither could be built again; anything while the catalog is
read-only or was written by a newer build; anything while a stack index or
manifest cannot be read; and a master's catalog record. A removed master that
a stack needs again is built again from its frames; until then the stack's
**Masters** view reports it missing.

The stack card reports `Calibration applied`, `Calibration set incomplete`, or
no calibration. It also shows input counts and any missing-file warning.
Calibration happens on raw CFA samples before debayering.

A master's catalog record also keeps what Seiza reported about each input
(samples kept, clipped and masked) and how many defective pixels it
replaced. A bias or dark master built from fewer than five frames is marked
thin, since a short set puts its own read noise into every light. A flat
master records Seiza's verdict on its set of flats: spots that change
across the set but sit in most of its frames survive into the master.

Lights that need different master sets are partitioned into calibration
sessions, and each light uses its session's masters. The **Masters** tab of
the [Calibration page](#browse-the-library) lists every recorded master. Choose
**Masters** on a completed mono or color stack to inspect its recorded files, their session and
channel usage, and available rejection statistics. The inspector supports
display stretch, native-size zoom, and unchanged FITS downloads. Missing cached
masters are reported without rebuilding them. See
[Inspect calibration masters](STACKING_PREVIEWS.md#inspect-calibration-masters).

## Export

Project and target exports add the raw frames matched to each selected light.
Two layouts are available; the default is unchanged.

**Grouped by target**, the default:

```text
BIAS/
DARK/<exposure>_G<gain>/
DARKFLAT/<exposure>_G<gain>/
<target>/FLAT/<filter>/SESSION_<night>/
<target>/LIGHT/<filter>/
```

**WBPP**, one root per frame type, for WeightedBatchPreprocessing:

```text
bias/G<gain>/
darks/<exposure>s_G<gain>/[DARKSET_<night>/]
flats/<target>/<filter>/SESSION_<night>/
lights/<target>/<filter>/SESSION_<night>/[DARKSET_<night>/]
```

Dark flats land in `darks/` beside the lights' darks. WBPP has no dark-flat
type: a dark flat is a dark it pairs to a flat by exposure, so a separate
folder would only mean adding one to WBPP twice.

Each light takes the calibration frames a stack would build its masters from:
the coherent set nearest the light per kind, not everything the library
matched. Flats stay under their target because PSF Guard matched them to that
target's lights, and under the night they were shot because two nights of one
target can need different flats for one filter. Merging either would have WBPP
integrate both into a single master flat.

Matching follows the settings in force for each light's rig (see [Tune the
checks](#tune-the-checks)); the CLI reads them from the registry. The flat
rotation, focal length and session limits decide which flats land in a light's
session folder, the dark settings decide which darks go and whether any do, and
a master from other software goes only when its setting uses it.

With **Leave out lights that can't be calibrated** on, every export leaves out
the lights a stack would, in either layout and from the dialog, the server
export directory, a download or the CLI: those whose gap is flagged. A check
set to **Check only** or **Off** lets them go. Each export says how many it
left out, with one and its reason: the export's summary, the CLI's output, a
`LEFT-OUT-UNCALIBRATED.txt` note listing every one in a download, and the WBPP
runner scripts.

Before placing a calibration frame, the export checks that its file is still
where the library recorded it, or can be found by name in the image folders,
and that the file is the frame its catalog entry describes. A frame that fails
the check stays out of the export and counts as missing on disk: the summary,
the CLI's output, the WBPP runner and a download's `MISSING-CALIBRATION.txt`
note list it by the path the library recorded. If a light's nearest flats fail
the check, the light takes the next nearest night's flats. If all its matched
flats fail, the light has no flats, with the reason **Flat files not found**.
With **Leave out lights that can't be calibrated** on, PSF Guard leaves that
light out, as it does a light with no matching flat.

With the setting off, an export keeps lights that have no flats, and WBPP
calibrates them without flats. Each export lists them, with one and its reason
(**No matching flat** or **Flat files not found**): in the summary, the CLI's
output, the run dialog, the WBPP runner and the `MISSING-CALIBRATION.txt`
note. A light is listed only when the library holds flats for its camera, so
a library without flats does not report every light.

The runner scripts also list the settings that differ from the defaults and
the rigs that export no darks. An export into a folder that already holds
an earlier one keeps the earlier files, and WBPP scans each frame folder whole,
so the runner warns when it finds frames this export did not place; remove
them or export to an empty folder.

In the WBPP layout the light's path carries the same night as its flats. The
runner passes `keywords=SESSION` with keyword grouping on, and WBPP reads the
value out of the `SESSION_<night>` folder: each night's lights calibrate with
that night's flats, bias and darks carry no session and serve every night, and
the nights integrate together afterwards. A light with no flats has no session
folder. The grouped-by-target layout only sorts the flats by night.

Darks get the same treatment when lights in one export need different ones:
when lights of one exposure and gain were matched to different dark masters
(say, each to its own complete night), each set of darks goes in a
`DARKSET_<night>` folder for its nearest dark's night, with a short digest when
two sets share a night, and each light's path carries its set. The runner then
passes `keywords=SESSION;DARKSET`. WBPP lets a calibration group serve a light
only when every keyword the group carries equals the light's, and prefers the
group matching the most (`keywordsMatchCount` in WBPP's
`BPP-FrameGroup.js`), so tagged darks serve only their own lights while bias,
dark flats and flats, which carry no `DARKSET`, serve every light. When the
lights of an exposure share one set of darks, nothing changes. This rule was
read from WBPP's source; it has not yet been run through PixInsight.

Choose the layout with `--layout wbpp` on the CLI, the `layout` query parameter
on the export download, or in the dialog every Export action on the overview
opens. The dialog starts from **Settings → Exports & integrations → Export defaults**,
which applies to both the desktop and browser apps. With the WBPP
layout the dialog also asks for WBPP's settings (quality preset, Fast
Integration, drizzle, autocrop, light rejection), which the runner script
passes; see [Stacking with PixInsight's WBPP](WBPP.md), which also covers
running WBPP on the server from the Library.

The dialog also asks whether to include ungraded lights (on by default, as
the stack previews do; rejects are never exported) and how the files land:

- **Copy** stands on its own: a clone or hard link where the filesystem
  allows, a copy elsewhere.
- **Link to the originals** writes symbolic links, so the tree costs no space
  and can point at a network mount. Whatever reads it must see the originals
  at the same paths, which suits a PixInsight on the same machine or on one
  that mounts the same share at the same place.
- **Reference in place** copies nothing. The export is three scripts:
  `run-wbpp.js` carries the frame list and hands it to WBPP from inside
  PixInsight, and `run-wbpp.sh` and `run-wbpp.cmd` launch it with the output
  folder. No frame travels on a command line, so the list has no size limit.
  The script includes WBPP from its standard install path per platform; edit
  the `#include` line for an install elsewhere. It can also run from
  PixInsight's Script > Execute Script File, writing to a `wbpp-out` folder
  in your home directory. The dialog's **Server path** is the folder the
  list is relative to, prefilled with what the database's image directories
  share; **PixInsight path** is the same folder on the PixInsight machine,
  if it differs. Server path `/mnt/barium/astrobin` and PixInsight path
  `P:\` list the frames as `P:/_ByTelescope/...`; `psfSourceRoot` at the top
  of the script is that value and can be edited later. A frame outside the
  server path keeps its full path. The originals' paths carry no session
  folder, so the script tells WBPP each frame's session itself and each
  night's lights still take their own flats. This mode needs the WBPP
  layout. On the CLI it is
  `--placement reference` with `--local-root` and `--remote-root`;
  `--placement symlink` links. In the browser, where an export is a zip
  download unless the database has a server export directory, **Scripts
  only** downloads the same three scripts as a small zip, pointing at the frames
  where they are on the server's storage; `placement=reference` on
  the download URL does the same.

A WBPP export also carries `run-wbpp.sh` and `run-wbpp.cmd`, which hand it to
PixInsight. WBPP 3.x is driven from PixInsight's command line rather than
through a script API, so these are the invocation itself: readable, editable,
and re-runnable. They default to WBPP's `loadOnly`, which loads the frames and
groups and then stops with the dialog open — its grouping and reference choices
are worth a look before an hour of integration starts. Delete that one line to
run the pipeline.

PixInsight prints nothing to the terminal in this mode, because WBPP writes to
its own console. A finished run and a failed one look alike from outside, so
read `wbpp-out/logs/*.log` for what happened; the results land in
`wbpp-out/master` and `wbpp-out/calibrated`. The scripts say so too.

The reference runner was also verified there: WBPP reads its parameters
from `Runtime.jsArguments`, which the core makes read-only, so the script
includes WBPP's entry file inside a function where a Proxy named `Runtime`
answers `jsArguments` with the list built in the script and everything else
from the real object, then calls WBPP's entry point as `WBPP.js` does. WBPP
reads a grouping keyword's value out of a frame's path, so the script also
replaces that reader with one that answers `SESSION` and `DARKSET` for its
own frames;
WBPP consults it on every regroup, so the value holds. It also checks that
every frame exists before handing the list over, because WBPP drops a frame
it cannot find without a word, and a wrong root would otherwise open an
empty dialog.
`#engine v8` at the top is what `WBPP.js` declares; without it the core
compiles the include with an engine that rejects WBPP's classes.

This was verified against WBPP 3.0.1 in PixInsight 1.9.4: the generated
invocation classified every frame from its `IMAGETYP` header, grouped by
binning, size, filter and exposure, built master bias, dark and flat, matched
the dark and flat to the lights automatically, and calibrated them.

Rejected lights remain excluded in either layout. Repeated calibration sources
are deduplicated per destination. Name collisions receive a numbered suffix.

## Catalog upgrades

PSF Guard keeps its own tables — the calibration library among them — inside
your Target Scheduler catalog. When those tables change shape, an existing
catalog is upgraded in place the moment it is opened, and the version it sits
at is recorded beside them.

Upgrades only ever add. That keeps two machines on different PSF Guard
versions able to read the same catalog: the older build finds every column it
knows about, and simply does not see the new one. It also means an upgrade
cannot lose anything you already had.

Frame grades live in a table of their own,
`psf_guard_calibration_frame_quality`, added without raising the schema
version, because a build refuses to import into, sync into or record
masters in a catalog whose version is newer than its own. PSF Guard 0.11
therefore keeps working on a catalog 0.12 has graded. It ignores
the table: it leaves out the darks the grade marks for stray light, which
it reads from the frame's own stray-light mark, and uses frames graded poor
for other reasons, or kept out by hand, as before.

A catalog that cannot be written — read-only storage, someone else's file —
is left as it is. PSF Guard says so in its log and opens the catalog read-only.
Calibration matching and recorded cached masters remain available when the
catalog has every column this build reads. If a stack needs a new master, it
continues without that master and explains that the catalog cannot record it.
If an older catalog is missing a required column, PSF Guard reports no
calibration library rather than failing part way through a stack. A catalog
written by a *newer* PSF Guard is read normally and can also reuse its recorded
cached masters; PSF Guard declines to change its schema or record new masters,
and says which way round the version mismatch is.

A catalog that has never held calibration data gets none of PSF Guard's own
tables written to it. They appear the first time you import calibration
frames. Starting the server can still add performance indexes — see below.

PSF Guard also adds two indexes to `acquiredimage`, the table Target Scheduler
records images in. This happens in the background once at server startup,
before catalog cache refreshes begin: building an index takes the catalog's
write lock, and a catalog that N.I.N.A. is writing to right then is left alone
and retried at the next server start. A catalog added while the server is
running likewise waits for the next start. Until then queries still work; they
just scan. Target Scheduler ships it without any, so looking up one
target's images meant reading every row of the table — seconds per query on a
catalog of a few thousand images, and repeated often enough to hold up the
Library page. The index names, `idx_psf_guard_acquiredimage_target` and
`idx_psf_guard_acquiredimage_project`, show who added them and that they
are safe to drop. Adding an index changes no data and no table: Target
Scheduler and N.I.N.A. keep working exactly as before, and simply run faster.

## Database transfer

**Merge catalogs** and `sync pull` copy rigs, profile bindings, raw
calibration-frame records, and their grades. A choice to keep a frame out or
use it anyway travels too; when both catalogs hold one, the later choice
wins. The preview counts the choices a transfer brings, since each changes
what the destination's masters are built from. When both machines cataloged
the same file under different IDs, the destination's choice stays with the
file. Flat groups you split or joined, and lights you put on a side of a
change or in a group, travel the same way, by flat and light GUID, the
later choice or reset winning. They do not copy generated master rows or cached FITS files because
those paths belong to the source machine. The destination
resolves a stale raw path by basename in its configured image folders, then
builds its own master.

As with other transfer work, the UI requires a dry preview before apply.
