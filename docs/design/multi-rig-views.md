# Multi-rig views

Status: **Proposed**, except §4.10, which is built. None of the
views are built. The answers in §7 are proposals the user has not confirmed;
settle them before phase 1.
Last updated: 2026-12-24

This record plans views across rigs. It extends
[Multi-database architecture](multi-database.md) and borrows from
[Director](director.md) and [Flexible mosaic panels](flexible-mosaics.md).

## 1. Problem

One target is often shot by more than one rig: Heart and Soul on the Askar 107
and the Esprit 100, or a mosaic whose panels Director splits between rigs. The
person wants to review, grade, compare, sequence, stack and calibrate it as one
piece of work.

The Library, Director and the project picker already treat these rigs as one
family. Every view after the picker shows one rig at a time: the header
switches rigs but never shows them together, and sorting, grouping, scoring
and stacking all assume one rig.

Terms:

- **Rig**: a registered database, usually one N.I.N.A. install. A
  *calibration rig* (`psf_guard_rig`) is narrower; one database can hold
  several.
- **Family**: the projects that stand for one piece of work across databases.
  Each **member** is one `(db, project)` pair; the **anchor** is the member
  the URL's `db` and `project` name.
- **Night**: one observing night, split at the catalog's night boundary
  (`catalog_night_boundary` and `night_of` in `src/server/sky_coverage.rs`),
  not at UTC midnight.

## 2. Current state

- **Header.** `ProjectTargetSelector`
  (`static/src/components/projectSelector/ProjectTargetSelector.tsx`) shows a family as one
  "N rigs" row (`projectSelector/ProjectFamilyOption.tsx`) whose entries each
  open one rig. `RigTargetSelect` (`components/header/RigTargetSelect.tsx`)
  offers one `(db, project, target | mosaic)` per option, grouped by rig; no
  option spans rigs.
- **URL.** `static/src/hooks/useUrlState.ts` holds `db`, `project`, `target`
  and `mosaic=1`. `useScopedDbId` returns `null` on merged routes; `scopeKey`
  drops scoring params when `db` or `project` changes.
- **Two family rules.** The Library (`components/library/libraryFamilies.ts`), the
  picker (`utils/projectTargetNavigation.ts`) and `RigTargetSelect` off
  `/plan` use "one project GUID in at least two databases". On `/plan`,
  `RigTargetSelect` uses the plan's links (`header/useCurrentPlan.ts`). A
  project attached to a plan from another database keeps its own GUID, so it
  is a sibling rig in Planning and a stranger everywhere else.
- **Precedent.** `mosaic=1` widens scope without dropping `db`. It groups
  Images by panel (`groupImagesByPanel` in `utils/imageGrouping.ts`), lists
  Sequence across panels (`MosaicSequence.tsx`), and keeps grading,
  calibration and stacking per panel (`crates/guard/server/src/databases/mosaic_scope.rs`).

| View | Across databases today |
|---|---|
| Library, Sky | Yes, through `useMergedPerDb` and `useMergedSkyCoverage` (`hooks/useDatabases.ts`). |
| Planning | Yes: rigs, framings, activation and finished stacks per rig. |
| Images (`GroupedImageGrid.tsx`) | No. One `['db', dbId, 'all-images', projectId, targetId]` query. |
| Detail, Compare | No. Image IDs are per-database integers; `ImageComparisonView` takes one `dbId`. |
| Sequence (`SequenceView.tsx`), Stacks (`stacks/StacksView.tsx`) | No. One database, one target or `mosaic=1`. |
| Calibration (`calibration/CalibrationPage.tsx`) | No. `useCalibrationHealth` fans out for the Library only. |
| Scoring (`crates/guard/quality/src/sequence_analysis.rs`), colour (`crates/guard/stack-preview/src/color.rs`) | No. One database each. |

## 3. Decision

Choose **Option C**: one widening flag, `rigs=all`, that works like
`mosaic=1`. `db` and `project` stay in the URL and name the anchor. Images,
Sequence and Stacks widen to every member of the anchor's family. Each write
names its frame's own database; selection and batch actions act on the anchor.

```
[Heart and Soul · 2 rigs ▾] [Planning] ┊ [All rigs · all targets ▾] [Images] [Sequence] [Calibration] [Stacks]

RigTargetSelect, open:
  ┌──────────────────────────────────┐
  │ All rigs · all targets           │  ← rigs=all
  │ All rigs · Heart mosaic (4)      │  ← rigs=all&mosaic=1
  ├ Askar 107 ───────────────────────┤
  │ Askar 107 · all targets          │
  │ IC 1805                          │
  ├ Esprit 100 ──────────────────────┤
  │ Esprit 100 · all targets         │
  │ IC 1848                          │
  └──────────────────────────────────┘
```

Not chosen:

- **A: a family scope above the project** (`/grid?family=<key>`, `db`
  optional). Every scoped view changes at once, `selected=` becomes
  `(db, id)` pairs, and the `db` rule that guards writes gets weaker. Merged
  lists also invite interleaving rigs, which reads as noise (§4.4).
- **B: one rig per view, faster switching.** Smallest change, but the person
  still cannot see both rigs' frames, nights or stacks together. C takes B's
  cross-rig Compare (phase 2).

## 4. The model

### 4.1 Family

`useRigFamily(db, project)` returns members as `(db, project)` pairs: projects
in other databases that share the anchor's GUID (trimmed, any case), plus,
when Director is on, the projects linked to the same plan (`catalog_slug` and
`source_row_id` from `GET /api/director/v1/plans`). Never names or
coordinates. Members keep a fixed order: the plan's rig order, else database
name A to Z. A family groups views; it is not sync identity. Targets
correspond across rigs only through Director panel ids.

### 4.2 URL state

- `rigs=all` sits beside `db` and `project`, never beside `target`, as
  `mosaic=1` does. `rigs=all&mosaic=1` shows a mosaic's panels across rigs.
- `rigGroup=inner` puts the rig inside the grouping mode; absent, the rig is
  outermost. `grouping` and `order` keep their values.
- The anchor follows the person. Opening, selecting or grading a frame of
  another rig moves `db` and `project` to that rig and keeps `rigs=all`.
- `scopeKey` treats the family as the scope while `rigs=all` is set, so an
  anchor move keeps scoring params. `useScopedDbId` returns the anchor.
- `selected=` and `current=` keep the anchor's integer IDs.

```
/grid?db=askar-107&project=5&rigs=all
/grid?db=askar-107&project=5&rigs=all&grouping=date&rigGroup=inner
/detail/88?db=esprit&project=9&rigs=all
/compare/412/88?db=askar-107&project=5&rightDb=esprit&rightProject=9&rigs=all
```

Images builds one merged list, not one grid per rig. Each member's rows come
from its existing `all-images` query, stamped with `db_id` as `useMergedPerDb`
does, and `db:id` keys React, grouping, navigation and the quality and
calibration-mark maps. Query keys do not change, so switching between one rig
and all rigs is warm. Phases 1-3 need no new endpoint.

### 4.3 Grading and selection

Keyboard grading and the grade buttons act on the focused frame and write
through `useGrading(frame.db_id)`; undo works per database. Selection belongs
to the anchor rig, because every batch action writes one database. Space on
another rig's card moves the anchor and starts a new selection there. Batch
grade, move, export and **Stack selection** act on the anchor. A remote rig's
heading says "copy of <peer>; grades return with Send grades".

### 4.4 Sorting

Order sorts frames within each rig section. Rig sections are groups, and
groups keep their place (#836), so a frame arriving on the Esprit never moves
the Askar's section. `order=newest` turns the frames inside each group
around; a flip at rest lands on the first card of the first rig section
(`hooks/useReorderAnchor.ts`). Never interleave rigs in one strip: two rigs
on one night alternate every few minutes. Time across rigs goes on a shared
axis instead: night, then rig in Images, and one lane per rig in Sequence.

### 4.5 Grouping

Rig is a placement around the modes in `types/grouping.ts`, not a new mode.
By default each rig is a section with the chosen mode inside it ("how is each
rig doing?"). With `rigGroup=inner` the mode is outermost and each group holds
a sub-group per rig: Filter puts the Askar's Ha beside the Esprit's, and Date
lines one night up across rigs.

- With a mosaic: panel, then rig, then mode, since Director assigns panels
  to rigs.
- Every group key in a merged list carries `db_id`.
- Date means night, by each catalog's boundary. The label is the evening's
  local date, so two rigs' nights line up by label.
- Filter names stay per rig: "Ha" and "H-alpha" do not merge.
- Sessions stay per rig; night, then rig is how they line up.

### 4.6 Quality scores

Scores compare across rigs only as per-rig ranks: `quality_score` is relative
to its own rig's sequence, so 0.4 means "poor for that rig" on either. HFR
(pixels or arcseconds), star counts, background, SNR and flux depend on
scale, optics, gain and filter, so a quality sort across rigs uses
`quality_score` or a per-rig percentile. Within a rig section, any measure.

Sequence scoring and statistical grading stay per rig; a pooled sequence
marks the coarser rig's frames as outliers. A second rig at the same site may
later label a frame, never reject it: its cloud is sky evidence, not evidence
about this frame's pixels.

### 4.7 Stacking

First, per-rig stacks side by side (phase 3). Building, calibration and
caching stay per rig; no new artifacts.

Then one stack from several telescopes: see
[One image from several telescopes](#410-one-image-from-several-telescopes).

### 4.8 Cross-rig colour composites

Ha from the Askar with RGB from the Esprit is the most useful combined
product. It needs registration across scales and a chosen output grid only;
each channel comes from one rig, so weights and rejection do not apply.

- `StackColorRequest` sources name `(db, project, target, filter, artifact
  revision)` instead of one `target_id` in one database.
- The output grid is the finer-sampled channel's, cropped to the covered
  region (`crop_report`).
- Automatic re-composition (`crates/guard/stack-preview/src/automatic.rs`) listens
  to every source database's builds.
- Mono and one-shot colour in one channel are refused.

### 4.9 Where cross-database artifacts live

Under the reference input's database:
`<cache>/<ref-db>/stack-previews/color/<job>/`. The manifest lists every
foreign input, and the job key includes each input's database slug, source
fingerprint and artifact revision. Budgets, the janitor
(`crates/guard/stack-preview/src/janitor.rs`) and database removal keep working per
database. A foreign input that disappears marks the job out of date. A plan
namespace would give every cache tool a second root and change key whenever a
project is attached or detached.

### 4.10 One image from several telescopes

Planned on 2026-12-23. A person who shoots a target with two or more
telescopes gets one stack for each filter, and one color picture, from all
of them.

#### What works today

| Where | Today |
|---|---|
| PSF Studio, from light frames | Stacks each telescope's lights on their own, then fuses the stacks of a filter. |
| PSF Studio, from stack files | Fuses two or more stacks of one channel. |
| PSF Studio, from a server target | Opens the stacks of one target in one catalog, or of a fused project. |
| PSF Guard | Stacks each telescope's lights in one catalog on their own, then fuses the stacks of a filter. A fused project does the same with projects of several catalogs, and composes color pictures from its stacks. |
| Mosaics in PSF Studio | Stacks each telescope's panels that touch, then fuses the stacks. |
| Mosaics in PSF Guard | As in PSF Studio, inside one catalog. |

Seiza has what is needed. `FusionInput::prepare` resamples a solved stack
onto any grid, and `fuse` weights each stack by how sharp and how clean it
is. Since 0.73.3 the stacks need not all overlap each other.

#### Two limits to remove first

1. **The fused stack covers one telescope's frame.** `fuse_stacks` uses the
   frame of the stack with the finest pixels. A wide telescope's sky outside
   that frame is dropped, and a stack that lies outside it cannot be fused.
2. **Each filter chooses its own frame.** Ha can end up on one telescope's
   pixels and OIII on another's. Color then has to register them again, from
   stars, across different pixel scales.

One **canvas** for each picture removes both: a sky position, an angle, a
pixel scale and a size that every filter is resampled onto once.

#### Mosaics

A mosaic and several telescopes meet in three ways, and all three use the
same steps:

| Case | Example |
|---|---|
| Every telescope shoots the whole mosaic | Two rigs each shoot all four panels. |
| The panels are divided between telescopes | Director gives panels 1 and 3 to one rig and panel 2 to another. |
| One telescope shoots a wide frame, another shoots parts of it | A close-up of the core inside a wide mosaic. |

1. Sort the lights by telescope and camera.
2. Stack each telescope's lights with the mosaic stacker, which keeps its
   lens correction. Panels of one telescope that do not touch become
   separate stacks: panels 1 and 3 above are two stacks.
3. Fuse all of those stacks on one canvas that covers every panel. Panels
   that do not touch are linked through the stacks between them, which
   Seiza can do since 0.73.3.

What limits the result:

- **Uneven depth.** A mosaic can have 40 frames on one panel and 5 on the
  next. `fuse` measures one noise level for each stack, and takes a depth map
  that says how the noise differs across it. The maps every new stack keeps
  supply the depth. Checked on four panels divided unevenly between two
  telescopes: the noise is within about 7% of one stack of all the frames, in
  every panel.
- **Uneven sharpness.** `fuse` measures one star width for each stack, so it
  does not follow panels shot on nights with different seeing. In a mosaic
  with a deep close-up whose stars were 11% wider, the close-up made the
  stars there 8% wider and cut the noise to a third. Not handled by panel
  yet.
- **Memory.** `fuse` needs about 16 bytes for each pixel of each stack, plus
  40 for each pixel of the canvas. Two mono stacks on a 300-megapixel canvas
  need about 22 GB. The canvas therefore uses coarser pixels when the finest
  scale does not fit. Fusing in tiles would remove the limit, but Seiza
  transforms each stack whole today.

#### Steps

Each step is one pull request unless it says otherwise, and is useful
without the next. Mosaics are part of every step from step 2 on.

1. **A canvas in the shared stacking crate, and a choice in PSF Studio.**
   `fuse_stacks` takes a canvas in place of the index of a part. A person
   chooses between two:
   - **One telescope's frame**: the frame of the telescope with the finest
     pixels, which is today's result.
   - **All the sky covered**: every telescope's field, at the finest pixel
     scale whose telescopes show at least a quarter of that sky, or a coarser
     one that fits in memory. A close-up covering 2% of a wide mosaic would
     otherwise make a 935-megapixel picture. The page shows the scale used.

   Every filter of a picture uses the same canvas, and a filter from a
   single telescope is resampled onto it too. A picture that is already open
   keeps its frame, so its crop and masks stay in place.
2. **Mosaics from several telescopes in PSF Studio.** Done. **Lights from
   several telescopes** also applies to a mosaic, and covers the three cases
   above.
3. **Fuse in PSF Guard, inside one catalog.** Done. The code that sorts
   lights by telescope and camera is in `psf_stacking::telescopes`, which
   both apps use. A target or mosaic with lights from two cameras gets one
   stack for each camera, and one card with the stack fused from those. The
   telescopes' own stacks are kept beside it for download and have no cards.
   A target's canvas is kept in `stack-canvases` below the stack folder, so
   its filters share one grid.
4. **Fuse across catalogs.** Done. `crates/guard/fusion` has the database,
   the job and the `/api/fusion` routes. A **fused project** joins projects of several
   catalogs, and is kept in a database of its own (see "The fusion database").
   It has a fused stack for each filter. This covers a mosaic whose panels
   Director divides between rigs. Each rig's own stack is built in its own
   catalog, with its own calibration frames, as today. The fused stack reads
   the finished stacks and never the frames.
5. **Color from the fused stacks.** Done. A color picture uses the fused
   stacks, or Ha from one rig and RGB from another. On a shared canvas the
   channels are already aligned, so this replaces the registration work in
   phase 4: each fused file's header has the canvas's id (`FUSCANV`), and
   channels with one id are not registered on stars. PSF Studio opens the
   result from the server like any other target.

   The color and Studio code read a catalog's finished stacks, so fused stacks
   are listed as one: a catalog with the reserved slug `fusion`, in memory,
   whose projects and targets are rows made from the fusion database. The
   numbers of those rows are kept in `fusion.sqlite` and never used again.
   Only the stack, color and Studio picture routes serve this catalog.

#### The fusion database

A project belongs to one catalog, and a catalog may be a Target Scheduler
database that N.I.N.A. also writes. A picture from several rigs belongs to
none of them. PSF Guard therefore keeps fused projects in a database of its
own, `fusion.sqlite`, beside the registry as `director-meta.sqlite` is. It
works with Director off, and nothing is added to any rig's catalog.

| Table | What it has |
|---|---|
| Fused projects | An id that never changes, a name, the sky covered, and whether its targets are the panels of one mosaic |
| Members | A catalog's registry id and a project's GUID |
| Targets | A name, the panel number for a mosaic, and for each member the target's GUID |
| Stacks | The target, the filter, the canvas and the finished file |
| Sources | For each fused stack, every stack it was made from (see "Where the data came from") |

- **It is not one of the databases.** It has no frames, grades or calibration
  files, and it is not listed among them, imported into or synced. Frames stay
  in their rigs' catalogs, and grading one there marks the fused stack out of
  date.
- **Files** are kept under `<cache>/fusion/`, laid out as any catalog's stacks
  are, with the canvas in `<project id>/`. A catalog can no longer be given the
  slug `fusion`. A new
  stack replaces the last one of its filter, and a sweep removes files that no
  project or stack in the database uses. The storage limit for old stack
  previews does not delete fused stacks.
- **The Library** lists fused projects above the other projects. A fused
  project's page shows the fused stacks and, under each, the rigs' own.
- **A catalog that is removed or cannot be read** leaves the fused project and
  its finished stacks. The page shows which rig is missing, and the stacks are
  not fused again until it is back or a person takes it out.
- **PSF Studio** opens a fused project from the server as it opens a target,
  and saves pictures to it.
- **Backups** include the database, as they include Director's plans, and the
  Studio pictures.

##### Where the data came from

Each fused stack keeps a record of every stack it was made from. The record
is written when the stack is fused and is never changed afterwards. It has:

- **The rig:** its name, with the telescope, camera, focal length and pixel scale from the frames' headers.
- **The place:** the catalog's registry id and name, the project's and
  target's GUIDs and names, and the panel.
- **The stack:** its revision and fingerprint, the filter's name on that rig,
  the number of frames and their GUIDs, the total exposure, the nights, and
  the calibration masters.
- **Its part in the result:** its share, star width, and how much of the
  canvas it covers.

The record has the names as well as the ids, so it can still be read after a
catalog is removed or a rig is renamed. The fused file's FITS header lists the
rig, telescope, camera, frames, exposure and share of each source, so the file
explains itself outside PSF Guard.

Pages link in both directions:

| From | To |
|---|---|
| A fused stack | Each source stack, its project on its rig, and the frames that went into it |
| A project's Stacks page on one rig | The fused projects that use it, and whether each is up to date |
| A project's row in the Library | Each fused project that uses it; a family of rows has one link |
| A plan's **Rigs** tab and summary | The fused projects of its rigs' projects, and what they lack |
| Framing's **Stack shown** | The fused stacks, drawn where their plate solves put them |
| A frame's details | The fused stacks it is part of |
| A color picture or a Studio picture | The fused project it is listed with, whose stacks link to the rigs |

A link whose catalog is missing shows the recorded names and why it cannot be
opened. The records have what an AstroBin export needs to list every telescope
and camera with its frames, exposure and nights. The export does not read them
yet.

This replaces the rule in §4.9 for what fused projects make. That rule
avoided a second place for files because its key would change whenever a
project joined or left. A fused project's id does not change.

#### Rules

- **Which projects belong together:** a shared Target Scheduler GUID or a
  shared Director plan (§4.1). Never a name.
  Step 4 suggests projects with the same GUID, and those with a target within
  1° of the project's. A plan's page starts from the plan's own rig
  projects, and says whether the plan has several panels. The plan and the
  fused project stay separate: neither stores the other's id, and the pages
  match them by the rigs' project GUIDs. A person chooses, and the choice is
  kept in the fused project. When a plan gains a rig or a panel, its page
  offers to add it, and nothing is added without a person.
- **Which targets belong together:** the same Director panel or the same
  target GUID. Otherwise PSF Guard matches the targets that point nearest to
  each other, within 1°, and a person confirms the match once.
- **Copies:** two catalogs can hold the same frames after a sync. Projects
  that share a frame GUID are not fused, since those frames would count twice.
- **Which stacks can be fused:** stacks of one filter that are plate solved
  from their pixels. A mono stack and a one-shot color stack are not fused.
  Comet stacks are not fused.
- **Where the result is kept:** with the fused project, with every source's
  catalog, revision and fingerprint in its key. A fused stack of two cameras
  in one catalog (step 3) stays with that catalog.
- **When it is rebuilt:** a new stack from any rig marks the fused stack out
  of date. When stacks are refreshed automatically, PSF Guard then fuses
  again, one minute after the last change, or after 30 minutes when changes
  keep coming.
- **What the coverage map shows:** for a fused stack, how much each telescope
  counts at each place. Fused stacks have no map today.
- **Jobs:** one tracked job, which fuses one project at a time. It reads the
  stacks that are finished, and holds the rigs' stack lease while it reads one,
  so no build replaces the file.

#### Checks before each step merges

Seiza 0.73.3 was tested on simulated fields for stacks that do not overlap,
so each step is also checked on real stacks from at least two telescopes,
and from step 2 on a real mosaic with uneven panels:

- stars line up within 0.3 pixels across the frame, edges included;
- star widths and noise in the fused stack are no worse than in the best
  single stack, where both cover the sky;
- no visible step in brightness where one telescope's field or one panel
  ends;
- the brightness of a galaxy or nebula is between that of the stacks it was
  fused from.

Step 1 was checked on H-alpha and OIII stacks from two telescopes with 1.19
and 1.03 arcsecond pixels, on both canvases. In H-alpha, 90% of the stars were
within 0.1 pixels of their place in each stack. Star widths and noise matched
the better stack, and no step showed where the smaller field ended.

The last check first asked for a match within 2% of the reference stack. That
cannot hold for these stacks. The ratio between the two telescopes was 0.22 for
stars and 0.15 for the nebula, as it would be with H-alpha filters of different
widths. No single scale fits both. Seiza's scale, 0.20, is between them, so the
nebula in the fused stack is a little different from either telescope's.

#### Open questions

1. **Which canvas is the default?** Proposed: **One telescope's
   frame** for a single field, since the outer sky of the other choice comes
   from one telescope and is softer and noisier than the middle. **All the
   sky covered** for a mosaic, which would lose panels otherwise.
2. **Does a fused stack appear by itself?** Proposed: a person builds it the
   first time, and the automatic refresh keeps it current after that.
3. **Two cameras in one catalog:** always fuse, or keep **Stack together**
   as a choice, as Studio does? Proposed: fuse by default and keep the
   choice.

A picture of a fused project (§4.10) is kept with that project instead.

## 5. Phased plan

**Prerequisites, done in `night-and-rig-grouping-fixes`:**

- Date grouping (`groupGridImages`) used the UTC date; it now uses the
  catalog's night boundary, for one rig too.
- `capture_profile_from_metadata` left out the instrument, so a merged
  catalog scored two rigs' 300 s, gain 100 frames as one sequence.
- `groupImagesBySession` keyed on `target_id` and the project's display name,
  so two databases' sessions could merge.

| Phase | Scope | User-visible |
|---|---|---|
| 0 | `useRigFamily`; scoring split by instrument (done) | Attached projects join families |
| 1 | All rigs in Images | Yes |
| 2 | `rigGroup=inner`, nights across rigs, Detail and Compare across rigs | Yes |
| 3 | Sequence lanes, Stacks by rig, Calibration family chip | Yes |
| 4 | Seiza PR: registration, reprojection, weights | No |
| 5 | Cross-rig colour composites | Yes |

**Phase 0: family hook.** The picker, `RigTargetSelect` and the Library
switch to `useRigFamily` (§4.1). The scoring split by instrument is done in
the prerequisite PR.

- *Files:* new `static/src/hooks/useRigFamily.ts`; `RigTargetSelect.tsx`,
  `utils/projectTargetNavigation.ts`, `components/library/libraryFamilies.ts`,
  `components/library/Overview.tsx`.
- *Tests:* a GUID family; a project attached with its own GUID; a lone
  project; Director off; a plan link without `source_row_id`. Extend
  `RigTargetSelect.test.tsx`, `ProjectTargetSelector.family.test.tsx` and
  `Overview.plans.test.tsx`.
- *Done when* the three surfaces list the same members, and an attached
  project shows as a sibling rig off `/plan`.

**Phase 1: All rigs in Images.** "All rigs · all targets" writes `rigs=all`.
Images builds the merged list (§4.2), grouped rig, then mode. Rig headings
show pixel scale (pixel solve or rig profile, labelled), counts and a rig
colour. Grading, selection and sorting follow §4.3-4.4. A frame opens in
Detail in its own database with `rigs=all`; next and previous stay in its rig.

- *Files:* `RigTargetSelect.tsx`, `hooks/useUrlState.ts`,
  `GroupedImageGrid.tsx`, `utils/imageGrouping.ts`,
  `hooks/useReorderAnchor.ts`; `App.css` gains `--rig-N` tokens promoted
  from `--framing-rig-N` in `director/FramingView.css`.
- *Tests:* URL round trip; a grade in the second section lands in its
  database; Space there moves the anchor and clears the old selection;
  scoring params survive the move; equal target IDs in two databases never
  share a group; newest first keeps sections in place. Playwright adds a
  second database through `POST /api/databases`.
- *Done when* a two-rig family is reviewed and graded from one Images view,
  each grade landing in its frame's database.

**Phase 2: grouping and navigation across rigs.** `rigGroup=inner` for
filter, Date and mosaic panel. Date as night across rigs: each member splits
at its own catalog's boundary, and nights line up by label. Detail's next and
previous walk the merged on-screen order. Compare takes `rightDb` and
`rightProject`, grades each side through its own database, and matches sky
scale from fresh pixel-derived solves only.

- *Files:* `utils/imageGrouping.ts`, `hooks/useUrlState.ts`,
  `ImageDetailView.tsx`, `utils/imageDetailRoutes.ts`,
  `ImageComparisonView.tsx`.
- *Tests:* `imageGrouping.test.ts` for each inner placement and for two
  catalogs with different boundaries; Detail stepping across a rig boundary;
  Compare grading each side into its own database.
- *Done when* one night reads across both rigs, and Compare shows an Askar
  frame beside an Esprit frame.

**Phase 3: Sequence, Stacks and Calibration by rig.** Sequence draws one lane
per rig on a shared time axis, each with its own analysis and score chart.
Stacks lists each rig's stacks under its heading; with a mosaic, each panel's
stack per rig on the sky overview. Calibration stays one database at a time;
with a family in scope its chip reads "Heart and Soul · 2 rigs ✕" with one
segment per member, above a read-only `useCalibrationHealth` summary.

- *Files:* `SequenceView.tsx`, `MosaicSequence.tsx`, `stacks/StacksView.tsx`,
  `stacks/MosaicStacks.tsx`, `calibration/CalibrationPage.tsx`,
  `hooks/useDatabases.ts`.
- *Tests:* lanes keep per-rig scores; Stacks headings per rig; a Calibration
  segment moves the anchor and opens that member's calibration rig.
- *Done when* Images, Sequence and Stacks all have an All rigs form, and
  nothing pools frames across rigs.

**Phase 4: Seiza groundwork.** Seiza now has the grid and the weights: see
§4.10, whose shared canvas replaces this phase for stacks that are plate
solved. The phase as first planned: Solve-seeded registration (a starting
transform from both images' WCS, refined on stars); reprojection onto a
caller-chosen TAN grid, SIP-aware for wide fields; sampling-aware weights for
combining resampled integrations.

- *Workflow:* a Seiza worktree and a reviewed Seiza PR. For testing, PSF
  Guard pins that PR's git SHA in every Seiza crate whose types cross the
  boundary. The user ships the Seiza release; PSF Guard moves back to
  released versions before its own PR merges.
- *Tests:* Seiza unit tests, plus real frames from two rigs near 1.04″/px and
  1.41″/px registering within 1 px RMS.
- *Done when* a Seiza release carries the three APIs.

**Phase 5: cross-rig colour composites.** §4.8 and §4.9. Before phase 4
ships, a raised Seiza `scale_tolerance` with a clear failure message may
serve as a first step.

- *Files:* `stack_preview/color.rs`, `stack_preview/automatic.rs`,
  `stack_preview/janitor.rs`, `components/stacks/stackColorSources.ts`,
  `components/stacks/StackColorPreviewPanel.tsx`.
- *Tests:* the job key changes with any input's revision; a missing foreign
  input marks the job out of date; the janitor keeps a job whose inputs live
  in two databases; a mono and a colour channel are refused.
- *Done when* Ha from one rig and RGB from another compose into one preview,
  cached under the reference input's database.

## 6. CLAUDE.md amendments

Each lands with its phase, not in this record's PR.

1. **Phase 0, GUID rule.** "A rig family is GUID kin plus Director plan
   links. It groups views; it is not sync identity. Targets correspond across
   rigs only by Director panel id."
2. **Phase 1, `db` slug rule.** "`rigs=all` widens Images, Sequence and
   Stacks to the anchor's family. `db` and `project` name the anchor, which
   selection and batch actions act on. Every image a view opens or grades
   names its own `db`; `useScopedDbId` returns the anchor." Phase 2 adds
   "Compare names a database per side."
3. **Phase 1, image evidence.** "Scores, statistical grading and capture
   profiles compare frames within one rig. Across rigs, sort by per-rig
   scores, never raw HFR, star counts or ADU."
4. **Phase 5, artifacts below the slug.** "An artifact built from several
   databases lives with its fused project, or under its reference input's
   slug when it has none; its cache key includes every input's slug and
   source fingerprint."

## 7. Open questions

1. **What makes rigs one family?** Proposed: GUID kin across databases plus
   Director plan links. Never names.
2. **Rig outermost or innermost by default?** Proposed: rig, then mode. It
   matches the Library and mosaics, and sections stay still as frames arrive.
3. **Does Date mean night everywhere?** Proposed: yes, as Calibration and
   AstroBin export already do. The prerequisite PR makes it so.
4. **Can one selection span rigs?** Proposed: no. A selection belongs to the
   anchor rig, because every batch action writes one database.
5. **Is a combined same-filter stack in scope?** Yes, decided on 2026-12-23,
   mosaics included. §4.10 has the steps; PSF Studio comes first.
6. **Can a target be narrowed across rigs?** Proposed: only by Director panel
   id. Without a panel record, picking a target leaves `rigs=all`.
7. **Two rigs in one database?** Proposed: keep members as `(db, project)`
   pairs, rely on the instrument split in scoring, and defer view support.
8. **Where does picking a family land?** Proposed: Images, Sequence and
   Stacks open on All rigs; Calibration opens on the rig with the newest
   frames.

## 8. Out of scope for now

- One selection spanning rigs, with `(db, id)` keys in the URL.
- Cross-rig sky evidence beyond an advisory label.
- Folding filter aliases across rigs; the AstroBin filter map could serve.
- An "all databases" grid. The merged view stops at one family.
