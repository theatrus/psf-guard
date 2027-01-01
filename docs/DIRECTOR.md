# Director management

Open a plan from the **Library** or the header's scope selector to work on
its framing, exposure goals and rig assignments. The Library lists plans
beside their projects. Open **Rigs** for live status and night schedules,
**Sky** for pointing positions, and **Settings** for rig setup.
Director stays the name of the plugin, the protocol and the API. This API
manages global project, site and rig identities in a separate meta database.

Target Scheduler with PSF Guard Sync is the main way to run a rig today.
Activation writes ordinary Target Scheduler projects, and Sync carries them to
N.I.N.A. Pairing a rig with the N.I.N.A. Director plugin is an early beta: a
paired plugin pulls its program, checks in captures and reports live status.
Live monitoring with PSF Guard Sync does not require Director and is not
labeled beta. The app marks Director plugin controls and camera modes
**Early beta**. Pairing does not allocate work or enable acquisition.

## Run a rig with the Director plugin

Open **Settings › Rig setup**, choose the rig, then open its **Plugins** tab.
The Director plugin's section shows pairing, reported equipment, work
permission and current work.

1. **Pair.** Click **Generate Director pairing code**. In N.I.N.A., open the
   Director plugin settings, enter the server URL and the code, then click
   **Pair**. The code works once and expires after an hour. The tab updates
   when the plugin pairs. The plugin needs HTTPS unless the server runs on the
   same computer or you allow plain HTTP in its settings.
2. **Equipment.** Connect the equipment in N.I.N.A. Director reports it
   automatically when the session starts, and PSF Guard applies the report
   without approval. The report includes the camera's default gain and offset from
   N.I.N.A. Director uses them for any exposure template left at the camera
   default (`-1`).
3. **Allow work.** Work is allowed automatically after the paired plugin's
   first equipment report. The plugin runs every plan activated
   on this rig, including plans you activate later. To keep a plan away from
   the plugin, leave it inactive on this rig. **Turn off** stops new work.
4. **Work.** This step shows the plugin's open work and last status. The
   plugin only contacts PSF Guard while a Director Session runs, so the step
   shows no status until then. To start, add **Director Session** to a sequence
   in N.I.N.A., turn on **Enable acquisition**, and run the sequence. If no
   activated plan can run on this rig, the step lists why.

Equipment reports and setup changes preserve work permission and the selected
plans. An explicit **Turn off** stays off until you allow work again. Removing
the allowed plugin still stops that plugin from taking new work.

When a rig has two paired plugins, only the plugin allowed to take work updates
the rig's equipment. The **Equipment** section shows the other plugin's report as
not applied. To use that equipment, select that plugin under **Allow work**, then
run its Director Session.

### Recover an interrupted session

With the matching Director plugin update, a new Run confirms idle equipment,
stops mount motion and guiding, delivers saved capture receipts and retires the
previous assignment automatically. PSF Guard retains images and assignment
history. Director requests fresh work using current accepted and pending image
counts. An uncertain operation is not marked successful and its old assignment
cannot run again. Automatic retries keep the current Run's original duration
limit; previous observing-night records no longer require manual removal.

### Use Director and Sync on one rig

Both plugins can stay installed and active, and each has its own code and
credential. Sync moves images and catalog data. Director runs acquisition, so a
rig on another computer still needs Sync or a folder copy to deliver its files.

To compare the two, change **Mode** in rig setup. The mode decides whether
PSF Guard plans the rig's nights as Target Scheduler or Director. Changing it
keeps both pairings, accepted equipment and allowed work. N.I.N.A. runs the
instruction in its sequence, so a plugin with allowed work still gets work in
Target Scheduler mode when the sequence runs Director.

Pairing Director sets the mode to Director only when the rig has no mode yet.
A rig set to Target Scheduler stays on Target Scheduler.

### Recover work from a removed plugin

Only the plugin that holds work can end it. Removing that plugin, or using
**Reset pairing** in the plugin while work is open, stops the rig from taking
new work.

1. Stop the Director Session in N.I.N.A.
2. In the **Work** step, click **Close work**.
3. Pair the plugin again if needed, then click **Allow work again**.

Attempts the plugin reported stay spent, and closing refunds nothing. PSF Guard
cannot count attempts the plugin never reported. **Close work** appears only
after the plugin holding the work is removed. A paired plugin ends its own work.

## Contribution File Uploads

In a rig's **Collaboration > Reports > Contribution files**, select accepted
images from an activated visit, then choose **Raw lights and matched calibration**
or an existing PSF Guard/WBPP stack, then choose **Upload pending**. Matching,
validation and checksums run in the background; normal uploads need no second
approval. **Inspect files** is optional. Raw uploads take exactly the calibration
inputs an export selects, including measured flat groups and matched dark-flat
dependencies. A transfer requiring
corrected flats asks for an existing stack instead of sending unsuitable raws.
WBPP stacks require confirmation of their input images because WBPP does not
currently record their exact membership here. File delivery creates no extra
exposure credit and does not submit a contribution report.

**Upload accepted collaboration files automatically** is a separate opt-in,
off by default. It uses the rig's bound database and can send raw packages or
matching PSF Guard stacks. WBPP delivery is manual. Keep grading and file
availability up to date; a source or calibration change holds the package for
review. Incomplete calibration also requires review when the export policy allows
those lights. Starfront must enable file collection for the project, and the
telescope credential must have a Discord owner.
Raw automation queues new exposures and changed source revisions without hashing
old frames on every scan. Held and canceled transfers stay reserved; use
**Review and retry** for exceptions. A new upload request cannot bypass an existing
review hold on the same images.

The header's background activity shows **Transfers**, with file/byte progress
and Pause, Resume, Retry and Cancel. A shared ledger records uploads per server,
project, remote owner, file kind and SHA-256 content revision. Previously uploaded
files, including shared calibration, are not sent again for another job at the
same destination. A different destination or changed bytes remain pending.
Receipts survive app or service restarts. An interrupted file restarts from its
beginning because the current server has no byte-range resume. An outage does not block check-ins or
local acquisition. Paused and attention states remain visible without a spinner.

Starfront currently receives files, not the per-light calibration manifest;
PSF Guard retains that manifest locally and warns during review. The coordinator
must still preserve the correct calibration associations. Original image files
are never changed. A temporary immutable copy of one upload file uses catalog
cache space while it is sent.

## Collaboration Sign-In

Collaboration is an early beta. The app marks a rig's **Collaboration** section
and a plan's collaboration assignments **Early beta**.

PSF Guard owns the collaboration loop. Director receives ordinary rig plans and
reports execution; PSF Guard Sync transports database changes and images. Neither
plugin needs a direct Starfront connection. The independent
[Starfront TargetScheduler Collab plugin](https://github.com/theatrus/starfront-targetscheduler-collab)
provides the outer loop for Target Scheduler users without PSF Guard. Use one
collaboration host for each remote agent to avoid duplicate assignments or reports.

Open **Settings → Databases & rigs → Overview**, open the rig database, then
choose **Rig setup**. The selected rig's header
stays above its setup. **Optics**, **Site**, **Limits and delivery**,
**Target Scheduler templates**, **Weather**, **Plugins** and **Collaboration** use a
section rail on desktop and a compact strip on narrow screens, separate from
the smaller collaboration tabs. Changes to **Optics**, **Site** and **Limits
and delivery** stay in the form when you switch tabs; choose **Save rig
profile** to save them. **Target Scheduler templates** saves each template on its
own; see [Rig exposure templates](#rig-exposure-templates).

In **Collaboration**, choose **Connect server**. The setup wizard has three
steps: **Server**, **Sign in**, and **Capture**. Enter the server's HTTPS URL
and remote rig name, then continue. PSF Guard offers browser sign-in or a pairing
code according to the server's capabilities.
For browser sign-in, open its approval page, approve there, then choose
**Check sign-in**. Registration does not join a project or enable acquisition;
configure this rig's filters, exposure lengths, binning, and color mode, then
choose **Finish setup**. You can close the wizard and resume with
**Continue setup** without enrolling a second agent. Optics come from the rig's
commissioned setup, not a second telescope profile.

Select a connected server to open its **Tonight**, **Automation**, **Capture**,
**Reports**, or **Connection** tab. Switching tabs or servers keeps capture
edits. Pairing leaves background work, activation and activity sharing off.

In **Tonight**, choose **Browse projects** to see compatible projects, then **Join** a project
or **Pull tonight's work**. Both use the rig's saved site to calculate its
noon-to-noon observing night and Moon context. **Night override** accepts a
different date without asking for Moon values. Set the observing site in rig
setup first. Joining gives consent
to a remote share; it does not start a sequence. **Review import** shows the
panel/filter visits. **Import draft** creates an ordinary inactive project
draft. Apply refetches the remote work and refuses a changed review.

In **Automation**, choose explicitly allowed joined or imported projects, then
enable **Pull tonight automatically**. The database follows the rig; there is
no database picker. Work is pulled once per rig-local observing night, not on a
15-minute timer. A durable checkpoint survives server restarts. Failed requests
back off and retry. A database lock retries the saved assignment locally rather
than fetching it again or skipping the night. **Refresh now** explicitly reruns
the saved automation,
including reports when enabled. It never joins projects for you.
**Activate on the rig** also applies safe assignments to that rig's database.
For a new untouched draft, Director uses a unique matching filter/binning
template, preferring the assigned exposure when several templates match. It
preserves the template's gain, offset and Moon policy. Ambiguous recipes need
review in Planning; edited or disabled recipes are never reconstructed. A new
assigned filter without a saved plan recipe also waits for Planning.

Automatic activation does not start NINA or push the entire database to a remote
peer. It also cannot expand a Director client's separately approved workload
scope. Use normal database sync for a separate telescope-side copy. Existing
plans remain available during outages or when a response omits an assignment.
The setup shows last success, next refresh, errors and held assignments. Failures
back off; reconnect after a rejected credential. A server restart restores the
saved policy and nightly checkpoint; detailed run counts are process-local.

Open that project's plan workspace, add one enabled rig recipe for each assigned
filter at its assigned exposure length, then select the rig's assignment under
**Activation**. Preview and Apply use the assignment's exact panels, camera
angles and frame counts, not an edited rectangular mosaic. This writes ordinary
Target Scheduler projects and exposure plans; use the existing database sync to
send them to NINA. Local priorities, scheduling limits and grading retries
remain in effect. Remote quality requirements govern contribution credit, not
permission for TS to run an exposure.

PSF Guard names each target for its panel. A mosaic's targets take the
target's name and the panel's number, as in `M31 Panel 3`. The collaboration
counts a project's panels from 1, and its own N.I.N.A. plugin shows the same
numbers, so Panel 3 is the same sky for every member. A project of a single
field takes the target's name alone. The **Collaboration** pages show the
same panel numbers.

Earlier versions named these targets with the panel's number counted from 0,
as in `M31 panel 2` for Panel 3. The next activation renames them, including
the project's targets that are not in that night's assignment, and the
preview lists each rename. With **Activate on the rig** on, the next
automatic activation renames them without a preview. Frames already shot
keep their file names, and N.I.N.A. saves later frames under the new name.
A target you renamed yourself keeps its name.

An assignment is not a deadline. Target Scheduler may finish it on later nights;
there is no extra nightly guard or forced stop. Reapplying it does not replenish
its quota. Activating reviewed newer work supersedes the old assignment, reuses
unchanged targets, and preserves captures and grades. Its new goal starts above
the accepted count when grading is enabled, or acquired count otherwise.

Enable **Submit contribution reports automatically** to queue and deliver eligible
contributions without an open browser. This separate opt-in checks for ready
images every five minutes and replays the durable outbox after outages, without
pulling tonight's work again or sharing live activity. It only uses activated
assignment provenance in the rig's database, groups frames by actual rig-local
capture night, revision, panel and filter, and applies the same evidence checks
as manual review. Missing files wait for arrival. Changed or incomplete cohorts
remain held; automatic reporting never invents missing measurements or changes
grades. Existing reports are not withdrawn or rewritten automatically.
Status separates delivery from acceptance. Rejected contributions and the
server's reasons stay visible across later idle passes and server restarts.

In **Reports**, the database is selected from the rig automatically. Select an
imported visit, its remote panel, and accepted images. The open image list refreshes
every 30 seconds and after catalog imports. Missing files appear only after they
arrive in a configured image folder. Newly arrived frames are not selected or
submitted by the manual view. **Review images** checks
GUIDs, saved files, exposures, fresh pixel solves and shared measured coverage.
Set **Observing night** to the night the selected images were captured, even if
the assignment was issued earlier. Candidates include a time-zone margin, so
review which images belong to that night. Activated targets associate captures
by stable target GUID, filter and assignment cutover time; delayed database sync
does not change their original task or revision. **Queue finalized contribution**
freezes the reviewed evidence. The review shows exposure, scale, focal length,
HFR, guiding, Moon, bandpass and camera data; unavailable measurements read
**Unknown**. If a selected image is no longer accepted, the refreshed view
withdraws that selection and its review. **Check in** delivers a bounded batch and keeps
failed or partially acknowledged batches for replay. A remote rejection is
recorded separately and never changes local image grades. Regrading or
withdrawing previously reported frames requires review; the public protocol
cannot replace a report with an equal or lower integration total. The same
saved image cannot be credited under two nights. Reports from mixed assignment
revisions require review rather than silently replacing an earlier aggregate.
Recorded exposure durations may differ from the assigned recipe by at most
0.1%, with a 10 ms floor and one-second cap, to tolerate shutter timing. Reports
use the actual saved durations and their mean, never planned integration.

**Share current activity** is off by default. When enabled, incoming Director
status forwards fresh activity and queued reports at most once per minute.
Target names and pointing coordinates remain private. Old or replayed status
never becomes current presence. Offline scientific reports retain their
original agent, task, panel and observing night.

Reports use a conservative common solved footprint. Frames without a current
pixel solve, disjoint footprints and unresolved calibration requirements are
held. Calibration must be recorded by the file's processing tool; a matching
master or a calibrated-looking filename is not proof. Director saves measured
guiding RMS in arcseconds (`PGGRMS`) and HFR with explicit pixel units (`PGHFR`)
in FITS and XISF headers. Pixel HFR is converted using that frame's solved
scale; raw-frame HFR is not reused for a resampled derivative. Missing guiding
data stays unknown, not zero. Bandpass comes from an explicit saved `PGBAND`
value in nm or a single-band filter label such as `Ha 3nm`, never the rig's
current configuration or the remote requirement.

Moon illumination uses the saved exposure midpoint. Separation uses the fresh
solved center and saved observing site, including lunar parallax. Missing site
coordinates leave separation unknown. These are planning-grade calculations,
not precision astrometry. An explicitly invalid saved timestamp is not replaced
with the current time.

For Director images, `PGCAPID` must match one acknowledged saved capture
receipt for this rig and its activated exposure goal. Images may arrive before
or after batch check-in, but review waits for both. Missing, malformed or
ambiguous receipts hold the report. The link never changes the catalog image
GUID used by Sync. Target Scheduler images without `PGCAPID` keep the existing
stable-GUID evidence path.
The reservation must also belong to that assignment's cutover interval. A
capture straddling an assignment change is held if its catalog timestamp and
receipt cannot resolve the same assignment; it is never relabeled as new work.

The server stores the agent token in `collaboration-credentials.json` beside
`config.json`. A custom registry uses
`<registry-stem>.collaboration-credentials.json` instead. Unix files use mode
`0600`; Windows files use a user-only ACL. The config directory must not be
writable by other ordinary users. Docker uses its existing writable config
volume and service UID, with no separate vault or unlock secret. Tokens are
plaintext on disk: restrict backups and do not include this file in diagnostic
bundles or shared configuration exports.

**Check connection** rereads the saved credential and checks the remote server.
If the credential file is missing, unreadable or the server rejects its token,
your agent registration, assigned work and queued reports are unchanged. The current
AstroCollab protocol cannot reissue that same agent's token. Recover it through
the server when possible, or explicitly add a new connection; reports belonging
to the old agent are never reassigned to the new one. **Disconnect** removes the
saved token for this connection. The agent stays registered on the remote server;
assigned work and queued reports stay saved. HTTPS is required except for explicitly enabled loopback HTTP tests.

### Leave a collaboration

Open the plan's workspace. Under **Activation**, **Collaboration assignments**
lists the plan's imported nightly assignments; click **Leave collaboration**.
The button needs an editor's account on a server with database management.
The dialog shows the collaboration's host and project and what leaving
changes:

- the plan's open assignments in the rig databases end, so new frames no
  longer count toward the collaboration;
- its imported assignments are removed;
- reports not yet sent are deleted and never reach the coordinator. To have
  them counted, deliver them first with **Check in** in the rig's
  **Collaboration** section;
- the record of reports already sent is removed. The coordinator keeps the
  reports it received;
- frames in reports lose their protection: removing rejects and deleting the
  project in the Library can then remove them;
- file transfers for it that have not finished are canceled;
- nightly intake stops importing the project. When the project was the only
  one a rig's intake listed, **Pull tonight automatically** turns off.

A database the plan links that is not registered on this server, or cannot
be read or written, does not stop you leaving. The dialog and the result
show a warning for it: the plan's assignments there stay open, though PSF
Guard no longer counts frames toward them. Register the database again in
Settings, then activate the plan; activation ends them.

The dialog also lists the rigs signed in to the coordinator and those that
are not. Click **Leave collaboration**. PSF Guard then declines the plan's
tasks at the coordinator with each signed-in rig's saved sign-in, so the
coordinator stops assigning that work to those rigs. The result reports
whether all, some, or none of the tasks were declined; for any that were
not, leave or decline the project on the coordinator's site too. When the
dialog closes, the Activation section shows what leaving did.

The plan stays as a plan of your own. It keeps its framing, exposures,
priorities and activation record, and its rig projects keep their targets,
frames and grades. The targets the collaboration assigned stay scheduled in
Target Scheduler until you change them. The plan's next activation uses the
plan's own framing, not the collaboration's panels. You can now rename,
attach, detach or delete it like any other plan.

To take part again, join the project from the rig's **Collaboration**
section, which creates a new task when the old one was declined, and review
the import. The review says that the import rejoins your
plan; **Import draft** links the plan to the project again and keeps its
name, framing, exposures and recipes.

## Project Priority

Open a plan workspace and unfold **Project priority**, which says where the
plan stands in the global order while folded, to order projects with the
up/down buttons. Save the **Global order** once for all rigs. A **Site override**
or **Rig override** can replace that list; check **Use inherited order** to return
to the parent order. A rig's **Planning site** supplies site inheritance without
changing the native location, horizon or safety monitor.

The highest eligible project runs first. Completed work, blocked filters,
unsafe conditions, horizon and meridian limits still prevent acquisition.
Objective priorities choose work within the selected project; they cannot move
a lower-ranked project ahead. New projects follow the saved list in name/ID
order until you rank them. The list supports up to 1024 projects, as many as
the plan list shows.

Saving replaces the old score policy for newly issued programs, not active
allocations. Without a saved order, existing scheduling behavior is preserved.
Issued programs carry the order as shared-core priorities, so NINA follows it
offline without needing a server request between exposures. Director sessions
with Automatic workloads and Live check-in detect changed priorities for the
same goals, finish the current exposure, park and reconcile, then request a
new authorized program. Manual/deferred sessions retain their original order.
The handoff preserves pending frames and spent attempts; it cannot resume the
old grant if the connection fails during release. The UI no
longer exposes per-project importance, weights, presets or switching scores.

## Scheduling Limits

A plan carries Target Scheduler's per-project scheduling limits: minimum time,
minimum and maximum altitude, custom horizon and its offset, meridian window,
filter switch frequency, dither interval, smart exposure order and flats
handling. Set the defaults once on
a plan's **Priority and defaults** tab, for every plan or a site (pick the
scope at the top). A rig's own are in its **Setup**, under **Limits and
delivery**, beside the planning limits Director plans with. Set one plan's own
on its **Rigs** tab under
**Scheduling limits for every rig**, where a table shows what each rig gets and where each
value comes from. An empty field inherits and says from where. Both save from
the page's save bar. Over the API they are the `scheduling` key of
`PUT /preferences/{scope}/{id}` for the **global**, **site**, **rig** or
**project** scope. The nearest scope that sets a limit wins
(project, then rig, then the rig's site, then global); one nobody sets keeps
Target Scheduler's default. `GET /rigs/{rig}/preferences?project_id=...`
returns the resolved values in `scheduling.values` and, in
`scheduling.sources`, the scope each came from.

Activation writes the resolved limits into each rig's Target Scheduler
project, so they hold when Target Scheduler runs the rig without Director. A
project the activation creates takes every limit; an existing one takes only
the limits some scope sets, so a value edited by hand in Target Scheduler that
no scope plans is left alone. The preview lists each change as
`<project> · scheduling limits`, for example
`minimum altitude 10° → 30°`. Columns an older Target Scheduler schema lacks
are skipped.

### Flats handling

**Flats handling** sets when Target Scheduler's flats instructions take flats
for a project's lights. The choices match Target Scheduler's project editor:

- **Off**: Target Scheduler takes no flats for the project.
- **Within 1 day** to **Within 14 days**: take flats no more than that many
  days after a night's lights. A longer period takes one set of flats per
  filter at its end.
- **Target completion**: take flats once every exposure plan of the target is
  complete.
- **Immediate flats only**: take flats only through Target Scheduler's
  Immediate Flats instruction, after each target's session.

To give every project on a rig the same value, open **Settings › Rig setup**,
choose the rig, and set **Flats handling** under **Limits and delivery**.
Click **Save rig profile**. The section below the field then lists each
project whose value differs. Click **Apply to N projects** to write the value
into every project in the rig's Target Scheduler database, including projects
with no frames yet. Projects that PSF Guard creates on the rig take it too. Target Scheduler stores the
value in the project's `flatsHandling` column: 0 for Off, the number of days,
100 for Target completion and 200 for Immediate flats only.

### Pause a Director plan around transit

In the plan's **Scheduling limits for every rig**, set **Avoid before transit**
and **Avoid after transit** independently, from 0 to 360 minutes. For example,
before **60** and after **0** pauses the plan for the hour before transit and
allows it again at transit. Director can use another eligible plan during that
pause. An exposure and its preparation must fit in the available time.

Leave a side blank to inherit from the rig, site or global scheduling defaults.
If none of those set it, Director uses the session's value in N.I.N.A. Zero is
an explicit override: it disables that side even when the default is nonzero.
These settings apply to Director and need the matching plugin update; they do
not write Target Scheduler's database or change N.I.N.A.'s meridian flips.
Already assigned work keeps its settings until Director requests fresh work.

### A rig's limits for every project

A rig's limits also reach the projects no plan holds, such as ones made in
N.I.N.A. Below the fields, **Target Scheduler projects** compares the saved
limits with every project in the rig's database, closed ones included, and
lists each one that differs with what would change. **Apply** writes them.
Each project takes what an activation would write: a plan's own limits for the
project it holds, a collaboration assignment's altitude floor, and the rig's
for the rest. The rig's value replaces one changed by hand in Target
Scheduler; a limit no scope sets stays as each project has it, and the list
shows those. Apply is refused when a project or the limits changed since the
list was read, and nothing is written; the list then reloads. A rig whose
database lives on a Sync peer sends the rows there afterwards, as activation
does. Nothing applies by itself: a project made later waits for the next
Apply. Over the API, `GET /rigs/{rig}/scheduling` returns the comparison and
its `digest`, and `POST /rigs/{rig}/scheduling/apply` with that `digest`
writes it. Apply needs the server's database-management permission.

## Exposure Moon Rules

Expand **Moon** in the exposure template library to enable per-filter avoidance.
The stored policy includes full-Moon separation (degrees), half-width (whole
days, 1 to 14), Moon-down-only eligibility and altitude relaxation. Disabling
avoidance preserves its saved values. Imported TS templates retain their rules;
activation writes the rules into rig templates. Changing a shared template's
rules creates a separate rig template instead of changing other plans.

The shared engine excludes blocked recipes before choosing a target. Objective
priority wins among eligible work; equal-priority work prefers the more
Moon-sensitive recipe, or follows [what moonlight costs](#limit-what-moonlight-costs)
on a rig with a moonlight limit. When only lunar restrictions block the remaining work,
the core returns `moon_avoidance`; the NINA session waits and, with Park on Wait,
parks. The immutable grant carries these rules for disconnected execution.
Automatic work requests need `prepared_target_v2` or `local_sequence_v2` for
enabled lunar policies. Older modes are refused, including request retries.

The formula follows Target Scheduler's `MoonAvoidanceExpert` at
`17b36a4f8580c687ad18f8b94127d7ca1a2a702e`: Lorentzian separation versus days from
full Moon, linear altitude relaxation of separation and width, and the
configured upper relaxation altitude as the Moon-down boundary (not necessarily
zero degrees). Missing legacy columns use TS defaults: off, 60 degrees, 7 days,
zero relaxation, -15/5 degree bounds and Moon-down off. Invalid saved rules are
reported instead of silently ignored. A Target Scheduler template with avoidance
on and rules outside these ranges is left out of the rig's template list and of
imported plans, and a warning says which; the rig's other templates work as
before. With avoidance off, Target Scheduler ignores the other Moon fields, and
so does Director: values outside the ranges then read as the defaults.

Execution intersects the allocated windows, horizon/meridian limits and lunar
windows for the entire preparation/exposure interval. Minute cells use shared
ephemerides with a conservative parallax/model/motion margin and a half-day
phase guard. These margins can defer work near a boundary. This is not precise
lunar occultation planning. Project order inherits globally with site/rig
overrides; inherited exposure Moon rules and detailed lunar telemetry remain
separate work.

## Where the store lives

Director is on for every server. The meta store is a separate SQLite file
beside the database registry: `director-meta.sqlite` next to `config.json`,
or `<registry>.director-meta.sqlite` for a registry with another name, so
`--registry /tmp/psf-guard-test.json` gets its own store. The desktop app uses
the same default. A server without `--allow-database-management` plans
read-only over its catalogs: plans, framing and rig profiles can be drafted in
the meta store, but activation, pushes and Target Scheduler edits are refused
with `403`, and no table is written into a rig database. Such a catalog is
planned under a derived identity (fixed by this instance and the file's path);
the first managing server to list it writes that same identity into the file,
so the rig does not change. `GET /status` reports `database_management` so the
page can say which kind of server it is on.

```text
psf-guard server --host 127.0.0.1 --registry test-registry.json --allow-database-management
psf-guard server --host 127.0.0.1 --registry test-registry.json --allow-database-management --director-meta /srv/psf-guard/director-meta.sqlite
```

`--director-meta` keeps the store at another path. The parent directory must
exist. A missing file is created atomically; an existing file must be a
recognized Director meta store. Catalogs, empty files, and unrelated SQLite
databases are not adopted. The normal server startup policy still requires
accounts for database management on a network bind unless the operator
explicitly trusts anonymous access. Prefer accounts; see
[authentication](AUTHENTICATION.md).

Back up the meta store with its SQLite-aware storage API before an upgrade.
Do not copy a live SQLite main file without its WAL. Stop older coordinator
processes before opening an upgraded store. HTTP backup, restore and path
switching are not exposed. Catalog adoption requires the explicit workflow below.

## Management screen

Plans live in the Library and the header; there is no separate list page.
The **Library** lists every project that has frames, and a plan shot by
several rigs is an outer pill there with a row per rig. The outer pill
carries the plan's stage (Framed, Planned, or Activated on N rigs) and a
**Planning** button (⚙ on a compact row) that opens the plan's **workspace**; a project shot by one
rig has that button on its own row and card, and the rows and cards inside
a family leave it to the outer pill. A state change locks that row's select
until the database has it. Below the projects, **Plans without frames** lists what the Library has no row for: plans
framed before any rig takes them, and plans activated on rigs that have not
captured a frame. Each shows its rigs and their project states, or that no
database takes it yet; **New plan** starts one and the pencil renames one.
A plan leaves that list for the projects above once its first frame arrives.
With the Database filter on, a plan stays in that list until the filtered
database has a frame for it, even when another rig's row has frames.
A plan closed on every rig stays out of it until Show asks for Closed, and
when a database's projects cannot be read, plans linked to databases are
left out rather than shown as empty.

The header groups the controls for the selected project together. The
**scope** includes the project picker (a plan shot by several rigs is
one row there, and the closed picker shows it with its rig count), the
**Planning** button for that plan's workspace, then a switcher for which rig and
target **Images** and **Sequence** show. For a plan shot by several rigs
the switcher lists each rig with its targets; for a lone rig it lists the
project's targets (mosaic panels by the part that sets them apart, the
full name as a tooltip), and with one target it is a label, "Rig · target"
over the database and target, set apart from the buttons since there is
nothing to choose. Used on
a workspace, the picker opens the chosen project's workspace; it also lists
plans no database takes yet, which open straight into theirs. Every view
button shows the page you are on the same way, filled. **Rigs**, beside
**Sky**, shows the rigs' status: a dot, green while every rig is running and
gray otherwise, with each rig's state in its tooltip. Rigs that never
called are left out of that check. Like the other
views it folds to its icon, here with the dot, when it is not the current
view. Hover over the icon or focus it with the keyboard to see the
count, such as `2 rigs · 1 exposing`, below it. The count shows the rigs
running when none is exposing, and the rigs online when none is running. The count stays beside
the icon while Rigs is open. It opens the **Rigs** page on its
**Live** tab from any view. The page holds every rig in one place: **Live**, the table of what each rig is doing and plans tonight, and
**[Nights](#nights)**, what each would shoot over the coming nights. **Show
the rigs on the sky** turns on the Sky's **Live** view: each reporting rig
drawn on the coverage map where it points now, with a list of the rigs
beside the map (choosing one turns the map to it). Rig setup and the
exposure template library are under **Rig setup** for a database under
**Settings → Databases & rigs → Overview** and **Settings → Presets →
Exposure templates**; a read-only viewer cannot open Settings, so **Rigs ›
Live** shows them both under the table, read only. Choosing a
project in the Review picker from the Library, Sky or a workspace opens
Images for it, and the workspace's own URL parameter (`plan`) stays behind, so a
plan you had open does not follow you into review.

The picker lists projects that have frames. Below them, **Plans waiting
for frames** lists plans on no rig and plans activated on a rig that has
no frames yet. Each entry shows the rigs without frames; choosing it opens
the plan's workspace.

Choose a project to enable **Planning**, including a project imported from
image folders. If its catalog cannot be planned, Planning opens the catalog
warnings and **Retry planning**. A file copied with the same catalog identity
as another registered database is excluded so it cannot become a second rig.
Use the original catalog for planning. Missing-GUID repair guidance appears
only when the selected project actually has no GUID.

A workspace lives at `/plan?plan=<key>`. The key is the Target Scheduler
GUID the plan's rigs share, so the same link opens the same plan on any
PSF Guard instance that holds those databases. Director's own plan id serves
instead when the GUID cannot: a plan with no database, one whose
rigs carry different GUIDs after an attach, or one whose GUID another plan
also holds, since a detached project keeps its GUID. Any rig's GUID still
finds its plan, and `plan=<database>:<row>` finds the plan of a project row
or says why the row has none yet (a project without a GUID cannot be
planned). Whatever the address, the page rewrites it to the plan's own key,
so history and bookmarks stay right. The workspace stays open through that
rewrite, unsaved edits and all, while opening another plan with edits
unsaved asks first, as leaving the page does. A workspace open when a detach makes
its GUID ambiguous stays on its plan; a fresh visit to such a GUID lists
the plans that hold it. An address that matches no plan says so and links
back to the Library. Opening a plan from a Library row carries that row's
database, so its targets and exposures editor is open on arrival. Old `/director` links forward: `directorProject` to its plan,
`directorSource` with `project` to that row, and anything else to the
Library with its scope, `directorShow` and `directorSearch` becoming the
Library's `show` and `q`.

**Live** is the operator's table of rigs, refreshed every fifteen seconds.
Each row shows:

- **Rig:** the name, and under it the link state from the server's receipt
  times of the plugins' calls: *Online* within three minutes of any Director
  or Sync call, *Quiet* within thirty, *Offline* beyond, *Never seen* before
  the first.
- **Now:** what the rig is doing, from its last Director status report
  (phase, target, current operation and how long, wait reason, safety, queue
  depth, and any errors it reported). A report older than ten minutes is
  marked stale rather than shown as the present. A Sync plugin that reports
  N.I.N.A.'s sequence adds a line: the running instruction (exposing with
  exposure, filter and count, autofocus, a slew, a wait with its end time,
  cooling, and others), how long it has run, and when the last frame, dither,
  autofocus and meridian flip happened. Without a Director report, that line
  takes its place.
- **Weather:** **Observed**, N.I.N.A.'s reported cloud cover, and
  **Forecast**, the site's forecast, one line each, or *No weather*. Hover a
  line to see the sensor or the forecast provider. The forecast providers are
  credited once, below the table.
- **Plugins:** the plugins that have called, with their contact times in the
  tooltip; frames Director saved that grading has not accepted yet; and, in
  red, any Sync action that was refused or failed, with its reason, until
  the same work succeeds later: an upload clears a refused upload, and a
  sync exchange clears one with the same operation (a merge clears a refused
  merge preview). A preview or export, which only reads, never clears a
  refused apply, and uploads never clear a sync exchange. **History** opens
  when each plugin last called and the database's recent plugin actions,
  newest first, from the Sync audit log. Calls that only test the connection, such
  as reading capabilities or asking for pending flat history, count as
  contact but not as actions.
- **Projects:** how many projects Target Scheduler has Active in the rig's
  database, including those a Director activation wrote, linked to the
  Library's Active filter for that database.
- **Tonight:** the rig's clear dark hours and the plans it would shoot.

Live lists the plans once when it opens, which gives every registered
database its rig, so a database used only by the Sync plugin appears before
anyone opens Planning.

**Settings → Databases & rigs → Overview** lists registered databases. Open a
database and choose **Rig setup** to see its field of view, pixel scale,
camera-reporting state and plugin status, then edit its equipment, site or
limits. **Library** opens its catalog. Use **Database & files** or **Sync**
for the same database, or the breadcrumb to return to the list.

The **workspace** for one plan has a summary at the top and four tabs. It
opens on **Framing**, which places the target, unless the address picks
another tab. On a phone, expand **Details** to see the coordinates, goals
and rig setup warnings. The warning count stays visible when you collapse
the details. The summary groups objectives with the same goal. For
example, if Red, Green and Blue share a goal of 50 frames per rig,
each rig needs 50 frames in each band. **Exposures** lists the objectives and, for
each rig shooting the plan, its template, exposure and frames per objective.
Each row also shows the rig's progress, accepted frames against what its
Target Scheduler exposure plans ask for, with the frames taken and rejected
beneath, and a status: **Off**, **Not activated**, **Done**, or the project's
state in Target Scheduler. The top row sums the rig: the plan's frames and
hours, its progress over every objective, and its status. An exposure plan
counts toward the objectives its activation wrote it for; one that sums
several objectives' frames shows under each, "shared with" the others, and
once in the top row (`shared_with` in the API). One taken in from Target
Scheduler goes to the objective with its template and exposure length (a
plan left at the template's default runs at that default), else the one
with its template, else the one with its filter's band.
`GET /projects/{id}/plan/progress` returns the counts.

Under a narrowband objective's progress, the row also shows its accepted hours
and their **dark-equivalent** hours: the moonless time that would match them.
Ten hours accepted at a cost of 2× are worth five. PSF Guard predicts the value
from where the Moon was during each frame and from
[the rig's measured cost of moonlight](#what-moonlight-costs). It does not
account for cloud. Accepted frames still decide when a goal is done. Frames
whose cost is not known are left out of both values; point at the text to see
how many. No hours appear for a comet, or for a filter with no measured cost.
`GET /projects/{id}/plan/dark-hours` returns the hours.
**Rigs** shows whether each rig matches the saved plan. If the project
has a different name in the rig's database, that name appears beside the
rig. **Add a rig** offers every
rig with a new project, which activation creates in its database, and every
project another plan holds in a database this plan has none in. A rig joins with a template for each
objective, from its database or the library; one with no template for any
objective's band says so and stays out. A library template the database
already holds, written there by activation or with the same filter, camera
settings and Moon rules, shows as the database's own and is not offered
again. **Disable exposures** keeps the rig's exposure settings. When you
activate the plan, Target Scheduler marks that rig's project inactive.
**Enable exposures** restores the same exposures. If the rig has no
project yet, **Remove from plan** takes it off the list. **Detach** gives
a database's project a plan of its own. Once the project exists in a
rig's database, expand **Target Scheduler settings** to edit that
project and its targets. Collapsing the settings keeps your edits.
Save them with the buttons in that rig's settings.

**Priority and defaults** shows the project order and scheduling defaults
side by side on wide screens. Click **Show this plan** to find the current
project. Click a position number, enter the new position and click **Move**.
The arrows move a project one place at a time. To change an inherited
order for a rig or site, clear **Use inherited order** first.

Scheduling limits are grouped under **Altitude and horizon**, **Timing and
transit** and **Exposure sequence**. Each group shows how many settings
you changed at this level. Expand it to see the values and their sources.

Expand **Unsaved changes** to review your edits before saving. If someone
else saved a change to the plan, choose **Reload** to see their version.
PSF Guard won't overwrite it with your unsaved edits.

After you save, **Activation needed** means a rig still needs the plan
or its framing, or the rig's database differs from the plan. The bar
explains which rig or setting needs attention. If a remote site missed
the last activation, you can send it again.
See [Rigs at another site](#rigs-at-another-site).

Click **Preview activation…** to review the changes in **Activate on the rigs**.
Only **Activate** writes them to the rig databases. You can open the preview
even when the summary says **Activated**. When the last activation had the saved plan, framing and rigs, the
label says **Activated** at once while the [check](#activation) runs, and
changes only if the check finds rows to write. Otherwise it says
**Checking the rigs…** until the check answers. When the check fails, or
cannot read a rig's database, the label says **Couldn't check the rigs**
(or the rig), with the reason in its tooltip, and no bar asks. The activation dialog's status line says
the same. On a server that does not write rig databases the summary
says **Drafts only** and no bar asks. Older links to the Plan, Rig
databases or Activate tabs open Exposures or Rigs. A plan with no linked database yet starts its framing
by looking a name up in the CDS catalogs or by typing a center; activation
then creates and links the Target Scheduler project in each rig database.
Its **Library** link goes back with the scope it came from. A project
Director has not taken in yet opens a page that finds or starts its plan.

Sites are shared records under **Settings → Presets → Sites**. Each rig
chooses a **Planning site** in **Rig setup → Site** and can override that
site's location or horizon in its own profile.

### Start a plan from nothing

A plan needs no images, database or Target Scheduler project to start.

1. Click **New plan** in the Library's toolbar, or choose **New plan...** at
   the top of the header's project picker.
2. Enter a **Plan name** and click **Create plan**. PSF Guard opens the plan
   on **Framing** with **Object name** ready for a target name, such as
   M 31. You can enter coordinates there instead.
3. On **Exposures**, click **Add objective** and choose its bandpass and goal.
   A rig joins a plan by shooting its objectives, so **Add a rig** and the
   rig switches on **Framing** stay disabled until the plan has one. **Rigs**
   and **Framing** show an **Add objective** button that adds an objective
   and opens **Exposures**. The objective starts on a band that some rig,
   or the template library, has a template for.
4. On **Rigs**, choose a rig under **Add a rig**. Activation creates the
   project in that rig's database.

Until its first frame arrives, the plan is listed in the Library under
**Plans without frames** and in the picker under **Plans waiting
for frames**.

### Rigs and plans appear on their own

When you open the Library or a view with the project selector, PSF Guard adds
each registered database as a rig and each Target Scheduler project with a GUID
as a plan. You do not need to enable planning or link the projects yourself.
PSF Guard stores a catalog id in each database, so it recognizes the same rig
after you move or rename the file. Each plan uses its project's name. Projects that share a GUID across databases, as Sync copies do, become
one plan with several rigs; projects that merely share a name stay separate
plans. The first time a project is listed, what Target Scheduler already
holds for it becomes Director's own drafts: its targets become the framing
(center and rotation from the rows, a grid of panels when the targets form
one, each panel named as its target is when the targets' names say so, the
rig's field as the panel size when its optics are known) and its
exposure plans become the plan (one objective per bandpass with the frames
a panel wants, bound to the template each plan uses at its exposure). A
second exposure length on the same filter does not add an objective, on
the import or when a following plan is read again: Planning never grows
objectives on its own. Activation then lists that plan under **Turns off**,
and **Take Target Scheduler's values** brings it in as an objective of its
own.
Director plans one target or one mosaic per project. A project whose targets
are separate, not panels of one grid, is drafted as its first target with
that target's own exposure plans, and the listing says so; Target Scheduler
keeps running the others. Activation leaves a rig to Target Scheduler, with
a warning, when its linked project holds more targets than the plan frames
there, so no target's exposure plans are taken over while others stay
unplanned. New
imports retain the source project's Low/Normal/High priority (0/1/2) on each
objective; missing, null or unknown priorities use Normal. Filters do not gain
priority from alphabetical ordering. Until someone saves the plan or its
layout here, or activates it, the plan follows its project: a listing after a
change in Target Scheduler (a desired count raised, a target moved) takes the
drafts in again under the same objectives, and keeps the survey and view the
person chose, the minimum overlap, and each panel's lock and shot geometry.
A target moved in Target Scheduler under a locked panel ends the following
instead: the drafts stay as they are, the operator's from then on. From the first save or activation on, the drafts are the
operator's and nothing is imported again. The meta store's `draft_import`
table records which project a plan came from and the revisions the import
saved; plans imported before schema 26 are marked when both drafts are still
the import's (revision 1, saved together) and nothing activated them. The
targets are measured in the plane of the mosaic's center, where N.I.N.A.
lays panels out, so a mosaic far from the equator still reads as its grid.

A project row without a GUID is skipped until it gets one. Target
Scheduler added GUID columns in its schema 22 and meant to give every
existing row one, but it only does so when a database stops at 22: one
upgraded from 21 or earlier straight to 23 in a single start keeps empty
GUIDs on every row older than the upgrade. Open the database under **Settings → Databases & rigs → Overview**, then
choose **Database & files**. The page explains missing GUIDs and offers **Fill in GUIDs**, which copies the file beside
itself (`<file>.before-guid-fill-<seconds>`) and then gives each empty row
in `project`, `target`, `exposureplan`, `exposuretemplate`,
`acquiredimage` and `profilepreference` a new GUID, touching nothing else;
`psf-guard -d <file> fill-guids [--dry-run]` does the same from the command
line. Close N.I.N.A. on that rig first, and fill the rig's own database
rather than a sync copy of it, so the GUIDs start where the rows do. A file
the server cannot write is reported with no button, and nothing is copied
or changed. The next listing takes the projects in as plans. A file
with no project table, or with more than 4096 projects, is reported in the
Library's plans section and left out. A file that is busy or cannot be
opened is shown as the last listing read it, with a warning; one no listing
has read since the server started keeps its plans' links, marked
`source_unread`, with no rows or progress. A file whose identity table
cannot be written yet is planned under the identity it will get, and a
later listing writes it. A record that cannot be read, such as a damaged
framing draft, empties only its own part of its plan's row, and the
warnings say which.

The identity table, `psf_guard_catalog_identity`, and the Director side
tables are plain SQL, so N.I.N.A., Target Scheduler and any SQLite tool open
the file as before; a table an earlier preview build created with `STRICT`
is rebuilt in place, rows intact, the next time PSF Guard writes it. Sync
never carries these tables: a planning push, a grade push or a pull moves
Target Scheduler rows only, so a database synced from a peer gets an
identity of its own when it is adopted here. Copying the file by hand does
carry the identity, and two registered files with one identity are one
catalog: the first by slug stands for it and the copy is listed in the
Library's plans section and left out of planning until it is removed from the registry
or its identity table is dropped.

### Attaching a database's project to a plan

Two databases that each made their own project for one target become two
plans, since their GUIDs differ. In the plan's workspace, below the rigs,
**Attach a project from another database** lists the
projects of other plans in databases this plan has no project in yet.
Attaching moves every database link of that other plan onto this one and
retires it; this plan keeps its own framing and plan drafts and takes the
other's only where it has none. Nothing in the rig databases moves: the next
activation takes the attached project's targets over where they stand, by
name, place, or as the lone target, and takes over their exposure plans for
the same work rather than adding twins. A lone target stands for a panel only
within a quarter of the panel's shorter side, and a target with frames that
sits further from its panel is left as it is with its frames: the panel gets
a new target, and the preview says how far away the old one sits.
**Detach** beside a linked database hands that project a plan of its own
again, named after the project; this plan keeps its drafts, less the work it
planned for that database's rig. When there is such work, Detach first says
how many exposure goals go and asks again (**Detach anyway**); the project
keeps its rows in Target Scheduler either way. This plan's activation record
forgets the rig, so its next activation neither sets the detached project
Inactive nor writes to it: a rig database's own record of which plan owns a
project follows the plan links, and activation updates it when a link moves. A plan never
holds two projects in one database, so attaching such a plan is refused.

### Plans are Library projects

A plan has no list of its own: it is its projects in the Library.
Rows and cards use the same pills in the same order: the database, Target
Scheduler's state there (Draft, Active, Inactive, Closed), accepted against
desired with a bar that reads **Done** once the goal is met, the grading
split, and the first and last capture with how long ago that was. A plan
shot by several rigs is an outer pill, **N rigs**, with the plan's total
progress, its stage and its Planning button, and one row per rig under it,
since each rig holds its own targets and exposure plans and can be ahead of
or behind the others. The Compact / Detailed choice is Settings → Review → Grading & display →
Library.

The **Show** select narrows the Library family by family: Active, Inactive
or Draft keep a family when any rig has that state; Closed and Done ask for
every rig; Still to shoot keeps what is neither done nor closed; with
Director on, No database keeps only plans nothing shoots yet. Closed projects sit in the
archive, which opens when Show or search narrows the list. The search box
matches project and target names. Both live in the URL (`show`, `q`), a
"Showing N of M projects" line says how much is hidden, and **Show all**
clears both. When the server runs with database management, a row's state
pill is a select: choosing Active, Inactive, Draft or Closed writes that
project row in Target Scheduler at once, the same edit the plan editor
makes. Each project in the archive has **Reopen**, which sets it Inactive in
its database: the project returns to the list, and Target Scheduler does not
select it until you set it Active. The plans with nothing captured yet follow
Show and search too; one that is Closed on every rig appears when Show is
Closed. A plan that is Closed on any rig has **Reopen**, which sets its
project Inactive on each rig where it is Closed and reports the result for
each.

With Director on, **Show › Activation needed** lists the plans whose rigs do
not have what is saved in Planning:

- the plan was never activated;
- its plan or framing was saved after the last activation;
- it shoots a rig the last activation left out;
- a rig's Target Scheduler rows differ from what the last activation wrote
  there, such as a goal, exposure, template, coordinates or rotation edited
  in N.I.N.A. or in the plan editor, or a change to the filter, gain,
  offset, binning, readout mode or default exposure of a template the plan
  uses; or
- a remote site or Target Scheduler file has not received the last
  activation.

A plan imported from Target Scheduler and never edited in Planning is that
project's own rows, so it is not listed. Frames taken, the project's state
and priority, and a target's active switch do not count as a change.

For plans in this list, hover over **Activation needed** to see why.
If you can edit rig databases, click **Preview activation…** beside
**Planning**. Check each rig's changes, then click **Activate**.
The dialog stays open to show the result after the plan leaves the list.

The server works this out from its records and one query per database, so
the Library does not run the workspace's full activation check for each
plan. Apply stores a fingerprint of the rows it wrote on each rig in the
activation record (meta schema 38). An activation from before this release
has no fingerprint, so its rows are only compared after the next
activation. A build older than schema 38 cannot open the store afterwards.

The Database filter (`dbfilter`), Show, the search and **Sort** all live in
the URL, so the header and a plan's **Library** link return to the same
list. The Library also keeps the last filters for the browser tab: when a
link opens it with no filter, it puts them back. A link back to a project
(one with `project` in the URL) is the exception, since a kept filter could
hide the row the Library marks. **Show all** clears Show and the search for
the tab too; the Database filter and Sort stay.

When the header's project picker shows **All projects** for one database,
the Library's Database filter shows that database too. Choosing another
database in the filter moves the header to **All projects** for it, and
**All databases** clears the header's database. While the header shows a
project, the two are independent.

To delete a project from one database, open its **Edit project** panel and
click **Delete project...**, or click **Delete** beside it under **Archived
projects**. The dialog lists what goes: the project's targets,
exposure plans and frames, with their grades and measurements. The image
files stay on disk. When the project has frames, type its name to confirm.
A plan that linked the project keeps its framing and its other databases
and no longer plans work for that rig; a plan left with no database moves to
the plans with nothing captured yet. Later syncs and imports skip a
deleted project, and its files, until you click **Allow again** beside it
under **Deleted projects**, below the archive. A project without frames
appears there once a sync has left it out. A sync from this catalog also
deletes the project in a catalog or rig it writes to, when nothing was
captured for it there. A project that comes back
arrives with a plan of its own; to rejoin its old plan, use **Attach a
project from another database** in that plan's workspace. Deleting needs an editor's
account and a server started with `--allow-database-management`. A plan with nothing
captured has a delete button beside its name under **Plans without frames**: it deletes the plan's project in each database it links, then
the plan. A plan whose rigs captured frames stays until those projects are
deleted. See [Project removal](design/project-removal.md).

The header's project picker follows the same rule. A project that lives in
several databases under one GUID is one row there, badged with its rig count
and listing every database; it opens to one block per rig, each with that
rig's images and targets, and typing any rig's name, database or target
finds it. The grid still shows one database at a time, so choosing a block
scopes the grid to that rig. Grouped by database in Settings, each rig keeps
its own row and lists the others.

## Protocol 1

Routes below start with `/api/director/v1`. Responses use the normal
`{success, data, error, status}` envelope. The API requires normal browser
authentication or a user API token when accounts are configured. The existing
trusted-loopback and explicit anonymous-access policies still apply when no
accounts exist. A database Sync key or pairing code does
not grant access. Read-only users may inspect identities but cannot mutate them.
All metadata routes also require the database-management gate. Scoped Director
client credentials are the limited exception to operator authentication described
below; Sync credentials remain unrelated.

### Pair a Director client

Early beta, like everything the Director plugin drives.

Rig setup's **Plugins** tab drives this API; see [Run a rig with the Director
plugin](#run-a-rig-with-the-director-plugin). To call it directly, adopt the
registered database first, then use its exact `catalog_id` and bound `rig_id`; get
the coordinator's `instance_id` from `/status`. Use an interactive read-write browser
session, or the existing explicitly trusted local/anonymous operator mode, to issue a
code:

```text
POST /api/director/v1/rigs/{rig_id}/pairing-token
{"coordinator_instance_id":"<instance UUID>","catalog_id":"<catalog UUID>"}
```

The response `data` contains `protocol_version: 1`, `coordinator_instance_id`,
`catalog_id`, `rig_id`, `pairing_token` and `expires_at_ms` (Unix milliseconds).
Codes start with `psfdpt_` and expire after one hour. Issuing another code for the
same rig invalidates its previous unused code, not its existing clients. Operator
API tokens and read-only sessions cannot issue, list or revoke Director clients.

The plugin exchanges the code without an Authorization header:

```text
POST /api/director/v1/pair
{"protocol_version":1,"pairing_token":"<code>","profile_id":"<NINA profile UUID>","client_name":"NINA observatory"}
```

`profile_id` must be a nonnil UUID; `client_name` is 1-80 UTF-8 bytes, without
control characters or leading/trailing whitespace. Requests reject unknown fields
and bodies over 4096 bytes. The response `data` is:

```json
{
  "protocol_version": 1,
  "coordinator_instance_id": "<instance UUID>",
  "catalog_id": "<catalog UUID>",
  "rig_id": "<rig UUID>",
  "profile_id": "<NINA profile UUID>",
  "client_id": "<client UUID>",
  "token": "psfdrc_<64 lowercase hex digits>",
  "scopes": ["program:read", "checkin:write", "status:write"]
}
```

Persist the token only in the OS credential manager, separate from Sync. Do not
log or display it. Store the nonsecret binding tuple with the NINA profile and
validate the response before replacing any previous pairing. Use HTTPS off a
trusted local network; pairing codes and tokens are bearer secrets. Do not follow
redirects with either secret. Responses are `Cache-Control: no-store`.

For subsequent requests send `Authorization: Bearer <token>` and exactly one
`X-PSF-Director-Profile: <canonical lowercase NINA profile UUID>` header. Only these
exact methods/routes are allowed, for the paired rig:

- `GET /api/director/v1/rigs/{rig_id}/program`
- `GET /api/director/v1/rigs/{rig_id}/allocation`
- `POST /api/director/v1/rigs/{rig_id}/allocation/start`
- `POST /api/director/v1/rigs/{rig_id}/checkin`
- `POST /api/director/v1/rigs/{rig_id}/status`
- `POST /api/director/v1/rigs/{rig_id}/equipment-reports`
- `POST /api/director/v1/rigs/{rig_id}/star-detection-settings`
- `GET /api/director/v1/rigs/{rig_id}/uploads`
- `POST /api/director/v1/rigs/{rig_id}/images`
- `POST /api/director/v1/rigs/{rig_id}/workloads/request`
- `POST /api/director/v1/rigs/{rig_id}/workloads/release`

Their existing coordinator/catalog query or body fields are still required and
validated. `star-detection-settings` is the exception: it accepts the Sync
plugin's star detection snapshot (see the data-transfer design record) without
`catalog_id`, reads the catalog from the pairing, and refuses a `profile_id`
other than the paired profile.

`uploads` and `images` carry the frames the plugin captures to the paired
database, also without `catalog_id`. `GET uploads` answers `enabled`, the
`reason` uploads are off when they are (including a paired database that is
not registered), and `max_bytes`, the largest image file the server takes. `POST images` takes one multipart `image` part and an
`X-Content-SHA256` header, exactly as the Sync upload does, and answers the
same upload response. Both plugins share the database's **Image uploads**
setting, receive folder, folder layout, header import, calibration matching
and audit log; Director uploads are logged as `director_image_upload`. An
older server denies both routes, which the plugin takes as no uploads. While
another upload imports into the same database, an upload waits up to 10 s for
it, then answers `503` with `Retry-After`, and the plugin tries again; `409` is kept for a refusal of the
file itself.

A ledger already reported by one rig cannot accept any sequence from
another rig, even if that rig has its own valid credential. Equipment registration,
planning edits and operator-wide status remain
operator-managed. A profile header asserts the profile context; possession of the
bearer token remains the authentication proof. It is not equipment attestation.

### Native equipment reports

The Director Session reports the connected camera, filter mapping and the
configuration fingerprint for that session's native horizon/meridian policy.
Acquisition can remain disabled.

PSF Guard applies a report from the client the workload policy allows. When the
rig has no policy, or the policy's client was removed, it applies a report from
any paired client. A rig's first applied report also creates a policy that allows
that client and every activated plan. A report from any other client stays staged:
`accepted_revision` is `null` and the rig's equipment does not change. A report
cannot activate a plan, create an allocation or grant a launch.

All routes below are relative to `/api/director/v1`:

- Paired `POST /rigs/{rig}/equipment-reports`: strict body fields are
  `coordinator_instance_id`, `catalog_id`, `report_id` (fresh UUID),
  `observed_at_ms`, `configuration`, complete `filter_names`, and optional
  `camera_defaults`.
- Operator `GET /rigs/{rig}/equipment-reports`: latest report per live paired
  client, including its client/catalog/rig/profile tuple, observation and receipt
  times, and nullable `accepted_revision` / `accepted_from_revision`.
- Interactive operator `POST /rigs/{rig}/equipment-reports/{client}/accept`:
  `coordinator_instance_id`, `catalog_id`, `report_id`, `expected_revision`
  (current rig profile revision, or zero). Returns the saved `RigProfile`.

Applying a report preserves optics, site, horizon, limits, sky quality and Sync
peer. It compares the exact report UUID and profile revision atomically. A report
older than fifteen minutes or a changed pairing is refused with `409`. An
outstanding allocation does not block a report: it keeps its own equipment
snapshot, and the plugin retires it through `reconcile`. Older observations
cannot replace newer reports. Repeating an identical report preserves its
original receipt time; retrying an acceptance is safe only while that accepted
profile revision remains current. Revocation removes pending reports, not the
rig's equipment. A receipt is not a readiness or acquisition permit.

Rig setup's **Plugins** tab shows each Director client's latest report and compares it
with the rig's equipment. Keep allocation admission a separate action.

`GET /catalogs/{slug}/rig/plugin` returns one rig's plugin state for an
interactive operator: `coordinator_instance_id`, `catalog_id`, `rig_id`,
`profile_revision`, the accepted `configuration` and `filter_names`, `clients`
with each `report` and `review` (`none`, `not_applied`, `accepted`),
activated `plans`, `policy`, `grant`, `last_contact_at_ms`, `camera_defaults`,
`left_out` and `work`. `work` is `not_allowed`, `off`, `ready`,
`plugin_removed`, `equipment_changed`, `setup_changed`, `plans_changed` or
`nothing_to_run`, and gives the reason a saved policy no longer issues work.
`nothing_to_run` means the policy allows work but the program the plugin would
pull has no goals. `left_out` lists what that program omits, and why.

A report may carry `camera_defaults`, `{"gain": 100, "offset": 30}`, beside
`filter_names`: the values N.I.N.A. uses when a sequence leaves gain or offset
at `-1`. Each is `null` when the camera has no such control. Applying the
report stores them in the rig profile. A recipe stays explicit: a template at
`-1` takes these values, and without them the program omits that template. The
field sits outside `configuration`, so it does not change a configuration ID.

A workload policy with an empty `project_ids` allows every plan activated on the
rig, now or later. A grant carries every activated plan, so a list refuses work
as soon as a plan is activated outside it (`plans_changed`).

A rig profile change moves the policy to the new profile revision and keeps
its `enabled` value and `project_ids`. When the change carries equipment, the
policy also takes the new `configuration_id`. An explicit **Turn off** stays off.

`POST /rigs/{rig}/workloads/{allocation}/close` closes open work whose client
was revoked. The body is `coordinator_instance_id` and `catalog_id`, and it needs
an interactive operator. Every attempt in the work's ledger stays spent. The
call answers `409` while the client exists or after the client released the work,
and `404` when the rig's current work is another allocation. Repeating a close
returns the same record, with `closed_at_ms` set.

Paired `POST /rigs/{rig}/workloads/{allocation}/reconcile` retires an interrupted
allocation so its client can request fresh work. The strict body fields are
`coordinator_instance_id`, `catalog_id`, `camera_idle`, `mount_stopped` and
`guider_stopped`. All three booleans must be `true`, or the call answers `400`.
Only the client that holds the allocation can retire it. Retiring does not mark
interrupted operations successful, and late receipts stay valid. The retired
allocation's attempts are not charged; attempts that earlier work spent stay
spent. The call returns `{"allocation_id": ..., "retired": true}`. Repeating it,
or calling it for work that was already released or closed, returns the same
answer and changes nothing. It answers `404` when the rig's current work is
another allocation.

An operator lists nonsecret client records with `GET /rigs/{rig_id}/clients` and
revokes with `DELETE /rigs/{rig_id}/clients/{client_id}` (both relative to the API
prefix above). Listing returns an array of `client_id`, `catalog_id`, `rig_id`,
`profile_id`, `client_name`, `created_at_ms` records; revocation returns
`{"revoked":true}` or `false` if absent. The limit is 256 clients per rig; revoke
unused records before issuing more. Every authenticated request rechecks the
credential and current catalog-rig binding. Invalid credentials, profile, or route scope return HTTP 401; disabled
management returns HTTP 403, and a write that timed out waiting for the
metadata store returns HTTP 503.

Metadata schema 11 stores only SHA-256 hashes of random 256-bit secrets in separate
Director tables. Code consumption and client creation commit together. A failed
write leaves the code usable; if a successful pair response is lost, issue a new
code and revoke the orphan client. Codes and clients survive restart; backups
contain their hashes, so protect backups and never run a restored coordinator
beside its source. Neither pairing nor receiving the current program is permission
to activate a durable ledger: allocation/refresh correctness remains a separate
delivery requirement.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/status` | Reports `protocol_version`, `enabled`, `instance_id`, and `database_management`. |
| GET | `/catalogs/{slug}/discovery` | Read project/profile evidence from one already registered catalog. |
| GET | `/catalogs/{slug}/mappings` | Optional `after` source-project UUID and `limit` 1-256; returns `catalog_identity`, optional bound `rig`, `items` and `next_after`. |
| GET | `/projects` | Optional `after` UUID cursor and `limit` from 1 to 256 (default 64). |
| POST | `/projects` | `{"id":"<caller-generated UUID>","name":"M31"}` |
| GET | `/projects/{id}` | Exact project UUID. |
| PATCH | `/projects/{id}` | `{"expected_revision":1,"name":"Andromeda"}` |
| POST | `/projects/{id}/attach` | `from_project_id`: the plan to absorb. Moves every database link of that plan onto this one, takes its framing and plan drafts where this plan has none, and retires it. `409` when both plans link the same database, `404` when the other plan is gone, `400` for a plan attaching itself. Answers `into`, `absorbed`, `moved_links`, `framing_taken`, `plan_taken`. |
| GET | `/projects/{id}/collaboration/leave` | What leaving the plan's collaboration removes: `collaboration` with the server's `host`, the remote project's ID and name, counts of imports, unsent and sent reports, reported frames, unfinished transfers and open assignments, the connections whose nightly intake lists the project, and `coordinator_reachable`. `warnings` lists linked databases leaving cannot reach, whose assignments stay open; `refusal` is set only for a plan that did not come from a collaboration. See [Leaving a collaboration](design/collaboration.md#leaving-a-collaboration). |
| POST | `/projects/{id}/collaboration/leave` | Ends the open assignments in the rig databases, removes the collaboration records and declines the plan's tasks at the coordinator. Returns `left` with `assignments_ended`, `warnings` and `coordinator` (`host`, `declined` tasks and `problems`). Needs database management and an interactive editor, as joining a project does. |
| GET | `/projects/{id}/deletion` | What deleting the plan deletes: its project in each database it links, with targets, exposure plans, frames and a digest, `collaboration` as Leave previews it for a plan from a collaboration, and `refusal` when the plan cannot be deleted. See [Project removal](design/project-removal.md#deleting-a-plan). |
| POST | `/projects/{id}/deletion` | `{"digests":{"<project GUID>":"<digest>"}}`. Deletes each project, then the plan; a plan from a collaboration leaves it in the same transaction. Returns `deleted` (with `coordinator` for a plan from a collaboration), `changed` with a new preview, or `stopped` with the error; the last two list the databases whose project went already. Needs database management, and an interactive editor for a plan from a collaboration. |
| POST | `/projects/{id}/detach` | `catalog_slug`, `source_project_guid` and `name`: moves that one database link onto a new plan called `name` and answers the new plan's identity. `404` when the link is not this plan's. |

The same identity operations and body/query shapes are available at `/sites`
and `/rigs`. The latter remains a compatibility API for prototype references;
normal clients should enable planning on a registered database instead. Identity
names never establish a binding. Identity routes do not grant credentials;
the separate pairing routes above do. Only a plan is deleted, through
`/projects/{id}/deletion`.

A global project identity is not a Target Scheduler project or a catalog-local
integer ID. Same-name projects stay distinct. Keep the caller-generated UUID
across create retries. Retrying the same ID and name is idempotent; changed
content under an existing ID returns `409`. Renames require the current revision
and increment it when the name changes. Reload after a revision conflict.

Listings return `items` and `next_after`, ordered by stable UUID rather than
name. Each page is a fresh read, not a long-running snapshot; restart a full
listing to discover concurrent inserts before its cursor. Request bodies are
limited to 4 KiB for identity operations, and unknown fields are rejected.

## Catalog adoption

Adoption is automatic (see above). The reviewed endpoints remain for tools:
`GET /catalogs/{slug}/discovery` lists a database's project rows with their
GUIDs and profiles, `GET /catalogs/{slug}/mappings` lists its links,
`POST /catalogs/{slug}/rig/preview|apply` binds it to a rig, and
`POST /catalogs/{slug}/adoption/preview|apply` links chosen rows to a chosen
plan with a preview digest. Same-GUID rows always join the plan that GUID
already has; a row cannot be moved to another plan through these calls.

## Configuration snapshots

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/sites/{site}/snapshots` | Optional `after` UUID and `limit` 1-256; returns `ids` and `next_after`. |
| POST | `/sites/{site}/snapshots` | Complete `SiteSnapshot`: `id`, `site_id`, `location`, `horizon`. |
| GET | `/sites/{site}/snapshots/{snapshot}` | Exact immutable snapshot owned by that site. |
| GET | `/rigs/{rig}/setups` | Optional `after` UUID and `limit` 1-256; returns `ids` and `next_after`. |
| POST | `/rigs/{rig}/setups` | Complete `RigSetup`: `id`, `configuration`, `site_snapshot_id`, `minimum_altitude_degrees`, `maximum_altitude_degrees`, `meridian_exclusion`. |
| GET | `/rigs/{rig}/setups/{setup}` | Exact immutable setup owned by that rig. |

Snapshot bodies allow 256 KiB, matching the shared-core bound, so native horizon
breakpoints are not thinned to fit an identity form. Send canonical horizon
content, never a local file path. The site/rig must already exist, and a setup
must reference a registered site snapshot. A POST whose owner differs from the
URL returns `400`; fetching an ID through another owner returns `404`.

The coordinator setup UUID is distinct from `configuration.id`, the native
equipment fingerprint. Keep both unchanged on retry. Identical retries return
the stored content; changed content under the same snapshot/setup ID returns
`409`. Create a new ID to change location, horizon, equipment or limits. These
routes do not select a latest/active setup, replace an in-flight assignment, or
make a registered rig eligible to acquire. See the typed
[configuration model](../crates/director/meta/src/configuration.rs).

These are operator APIs using ordinary user authentication. Scoped Director
credentials cannot edit snapshots or register equipment. Assignment issuance and
snapshot editing remain separate work. Do not put an operator API token in a
plugin profile as a substitute for pairing.

## Rig profile

Each database bound to a rig carries one mutable rig profile in the meta
store: optics, site, horizon, sky quality, altitude and meridian limits, and
the camera configuration the N.I.N.A. plugin last reported. Plans read it;
activation later freezes an immutable setup revision from it. A profile grants
nothing.

Open **Settings**, choose the database, then **Project planning links**. Once
planning is enabled, the **Rig profile** card sits above the mapping table.
**Use frame headers** copies the sensor size, pixel size, focal length,
aperture and site from the newest frame whose file the server can find; the
card shows the file so a stale header is never mistaken for a measurement.
Every section shows where its values came from: frame headers, set by hand, or
reported by the plugin. The field of view and pixel scale update as you type.

**Mode** at the top of the card says who picks the rig's work: **Target
Scheduler**, from the rig's database, or **Director**, through its N.I.N.A.
plugin. Night plans schedule the rig by its mode, and it decides whether a
night takes Director overrides or Target Scheduler settings (see [Who
decides a rig's night](#who-decides-a-rigs-night)). Until a mode is set,
neither is chosen, and the card says which one PSF Guard guesses: a rig
that has reported its equipment and runs an enabled workload policy is
Director's, and every other rig Target Scheduler's. Choosing either, the
guess included, sets it. Pairing a Director plugin sets the mode to
Director only when none is set. With Director chosen, the card lists what
Director needs there: the plugin paired, and the rig's equipment accepted. The mode
grants the plugin nothing, and N.I.N.A. still runs whichever instruction
the rig's sequence holds: Target Scheduler's or Director's.

![Rig setup's Mode set to Director, with the plugin paired and the rig's equipment reported](images/rig-mode.png)

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/catalogs/{slug}/rig/profile` | The rig, its profile (revision 0 when nothing is saved), the computed `field_of_view`, and header-derived `defaults`. `404` until planning is enabled on the database. |
| PUT | `/catalogs/{slug}/rig/profile` | `expected_revision` plus `optics`, `site`, `horizon`, `sky_quality` (each `{value, source}` or `null`), `limits`, `peer_id` (a registered Sync peer or `null`), and an optional `mode` (`target_scheduler` or `director`; `null` returns the rig to the guess, and left out keeps the mode). Sources may be `manual` or `frame_headers`; `409` when the revision moved, `400` for a peer this server does not know. The plugin's configuration is kept as stored. Both routes return `mode`: the mode `set` (`null` while guessed), the `runtime` night plans use, and whether the plugin is `paired` and its `equipment` reported. |
| GET | `/catalogs/{slug}/rig/removal` | What [removing the rig](#remove-a-rig) deletes: `removal` with `rig`, `plans`, `plugins`, `blocker` (`open_work` or `null`) and `collaboration` (the rig's records stay), or `null` when the database has no rig. |
| PUT | `/rigs/{rig}/equipment` | Plugin report: `coordinator_instance_id`, `catalog_id`, core `configuration`, `optics`, optional `site`, `horizon` and `limits`, and `reported_at_ms`. All three identities must match this server's binding or the call returns `403`. An identical report does not bump the revision. |

### Remove a rig

Choose **Remove** beside the database under **Settings › Databases & rigs ›
Overview**, or on its **Rig setup** or **Database & files** tab. This needs the desktop app, or a server started with
`--allow-database-management`. The dialog lists what goes. The database file and
its images stay on disk.

PSF Guard deletes the rig's settings, Director history and plugin pairing, and
you cannot undo this. Plans stay: each loses this rig's part, and other rigs keep
theirs. Adding the file back later creates a new rig, and its projects arrive as
new plans.

PSF Guard refuses to remove a rig with open work: choose **Close work** on the
**Plugins** tab, then remove it. `DELETE /api/databases/{id}` answers `409` in
this case and changes nothing. A rig with collaboration records keeps them, since
they can hold reports not sent yet: only the database leaves PSF Guard, and
adding the file back restores the rig. It answers `rig_removed` beside `removed`. When
the database file cannot be read, PSF Guard may not find its rig: the database
is removed, and the rig's records stay.

**Remote site** picks the Sync peer that holds the rig's real database when
the rig runs on another PSF Guard. The database registered here is then a
copy pulled from that peer, and activation pushes the plan back to it; see
[Activation](#activation). Leave it at **This server only** for a rig whose
N.I.N.A. syncs with this server through the Sync plugin.

Optics hold the unbinned sensor size in pixels, pixel pitch in micrometres,
effective focal length and clear aperture in millimetres, and how the camera
angle can change: a rotator, turned by hand between sessions, or fixed. Frame
headers written by N.I.N.A. record the binned pixel size and image size, so the
server folds both back to the sensor before offering them. Typed models:
[optics](../crates/director/core/src/optics.rs) and
[profile](../crates/director/meta/src/profile.rs).

## Sites and horizons

A site holds a location (latitude, east-positive longitude and elevation) and
a horizon. Add or edit shared sites under **Settings → Presets → Sites**. Each
rig chooses its **Planning site** under **Rig setup → Site** and takes the site's
location and horizon. A rig's own values win: a location typed into its card,
and a horizon pasted there or reported by the N.I.N.A. plugin. Leave the
rig's fields empty to use the site's. The card says where planning takes each
from. Feasibility, the visibility chart and the program sent to the plugin all
use this resolved location and horizon; without one, a rig has no location
and the horizon is flat at its minimum altitude.

A site's **Time zone** is the clock its rigs' night marks and overrides are
entered and shown in, such as America/Los_Angeles. Left at the browser's,
each browser shows its own. Nights still run from noon to noon at the
site's longitude, whatever the zone.

A horizon is a N.I.N.A. `.hrz` file: one `azimuth altitude` pair per line in
degrees, separated by spaces, tabs, commas or semicolons, with `#` for
comments. Paste it or upload it, and download it back as a `.hrz` for
N.I.N.A. The server reads the file and sorts the points. It completes the
curve at 0° and 360° as N.I.N.A. does: a file with only one of the two gives
the other the same altitude, and a file with neither gives both the altitude
of the point nearest north.

A file may list one azimuth on several lines to draw the upright edge of a
building. PSF Guard takes the highest of those altitudes, so a target must
clear every line. N.I.N.A. takes the last line's altitude, so at that one
azimuth PSF Guard may plan more strictly than N.I.N.A.

The server refuses a line that is not two numbers, an azimuth outside 0 to
360, and an altitude outside -90 to 90; the error says which line.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/sites/{site}/profile` | The site and its profile: `location` and `horizon`, each `{value, source, reported_at_ms}` or `null`, `forecast` (`{provider, cloud_threshold_percent, dew_limit_celsius?}` or `null`), and `revision` (0 when nothing is saved). `404` for an unknown site. |
| PUT | `/sites/{site}/profile` | `expected_revision` plus `location` and `horizon`, each `{value, source}` or `null`, and `forecast`: `{provider, cloud_threshold_percent, dew_limit_celsius?}`, or `null` or left out to turn forecasts off. `dew_limit_celsius`: whole °C from 0 to 20; an hour that close to its dew point, or closer, is not clear. Left out, dew is ignored. Sources may be `manual` or `frame_headers`; `409` when the revision moved. `422` for a forecast without a location. A new provider, or a location about a kilometre or more away, discards the stored forecast and requests a new one; turning forecasts off discards it. |
| POST | `/horizons/parse` | `{text}` holding a `.hrz` file; returns the canonical `Horizon` or `400` with the line it could not read. Stores nothing. |

`GET /rigs/profiles` carries each rig's resolved `site`: the planning `site`
it uses, `location` and `horizon`, and `location_from` and `horizon_from`
(`rig`, `site` or `none`). Typed model:
[site profile](../crates/director/meta/src/site_profile.rs).

To see what a site's horizon and a rig's altitude limits leave in view,
open a plan's **Framing** tab; see [Sky in view](#sky-in-view).

## Framing view

Open a plan from its Planning button in the Library, or pick its project in the
header and choose **Planning**. The workspace is a wide screen:
**Framing** comes first. The sky takes the width the window has and the
height left once tonight's visibility strip fits under it, and that column
stays put while the form beside it scrolls, so the horizon chart is always
on screen; the plan and activation sit under it side by side, and the linked
databases last.

The sky is drawn the way N.I.N.A.'s framing assistant and the Sky view draw
it: a stereographic globe about the center of the view, so a drag turns the
sky under the pointer and a rectangle away from the center leans with its
local north. A drag works one of two ways, as in N.I.N.A., chosen by the
**Rectangle** and **Sky** buttons at the top of the stage. **Rectangle**
(the default, like N.I.N.A. with a survey image): drag the rectangle to move
the target, and drag the sky to look around without moving it. **Sky** (like
N.I.N.A.'s sky atlas): the rectangle stays where it is and dragging anywhere
turns the sky, and the target with it; Shift-drag looks around without
moving the target. The turn button beside them keeps the rectangle upright
and turns the sky by the camera angle instead, N.I.N.A.'s "rotate sky"; the
compass shows where north has gone. The buttons after it switch the layers:
the equatorial grid, the constellations, deep-sky marks, comets and
asteroids, and the Sun, Moon and planets. Every choice is remembered in the
browser. Scroll or use the corner buttons to zoom, from three arcminutes
across out to a hemisphere; the zoom follows how far the wheel or trackpad
moves, so a swipe zooms as much as the same distance of wheel notches.

The survey picture follows at every zoom, out to a hemisphere: the server
renders it at the width asked for, and the offline maps composite every tile
of the set for a wide view in a fraction of a second (decoded tiles stay in
memory between renders, and a wide view takes the small versions of each
tile). Over it sit constellation figures and names once the view is wide
enough, and an equatorial grid whose spacing follows the zoom, with
declination labeled down the left edge and right ascension along the top;
drawn stars and the Milky Way band stand in only until a picture is up.
Marks show what is in the field. When the server holds the Seiza object
catalog (the same one the astrometry uses, see `astrometry.objects` in the
registry), deep-sky objects are drawn at their catalog size and angle,
brightest and largest first, with a label for the most prominent; when it
holds the minor-body catalog, comets and asteroids are placed for the moment
the view is looked at (comets with their tail direction, asteroids with
their motion); and the Sun, Moon and planets come from a built-in ephemeris
good to a few arcminutes. Each layer has a button at the top of the stage,
and says on the stage in a few words when its catalog is not on this
server; the note's tooltip gives the reason. Deep-sky
marks start on; comets, asteroids and the solar system wait for their
button, since a zoomed-in field otherwise fills with faint asteroids.
**Catalogs marked** under **View** picks the catalog families that get
marks: Messier, NGC, IC, Sharpless, LDN and LBN start on, the map an imager
frames by; Barnard, vdB, SNR, UGC, WR, PGC and HD wait for a chip, PGC and
HD above all, since PGC lists hundreds of faint galaxies in any field and
HD every star the survey already shows, and with them in, the limit of 300
marks left no room for the nebulae and clusters.
The choice is remembered in the browser and sent as `catalogs`. A mark is a
catalog place, not pointing evidence; the survey picture and the plate solve
say where things really are. The
projection is stereographic, in the browser, on the server's survey images
and on the offline maps alike. The picture is drawn on the GPU: for every
frame, each pixel of the stage looks along its direction on the sky and
samples whichever of the tiles fetched so far holds it, finest first, with
the same arithmetic the server used to render the tile run in reverse. So
the picture sits under the grid and the rectangle exactly at every zoom
and turn while the pointer moves, a newly landed tile changes nothing but
detail, and the tiles around and above the view stay on hand for a pan or
a zoom step. A browser without WebGL gets the newest tile laid in through
one fitted transform instead, which is right at the center of the view. At framing widths the projection is the
tangent plane to within a pixel, and the readout under the stage gives the
width of sky the stage really spans. The rotation handle lives on the
target's own plane, so it stays on the rectangle's up direction wherever the
view is.

**Framing** shows the sky around the project's first target on a survey
image, with the target's catalog coordinates and rotation already filled in,
the way N.I.N.A.'s framing assistant does. When the server holds N.I.N.A.'s
offline sky maps (below), a new framing starts on the offline DSS map and the
narrowband maps lead the chips, so framing works with no network at all.
**Find a target** offers names as you type: the server's Seiza object
catalog answers from its name index (designations, common names and
aliases, one row per object with the kind beside it) with no network at
all, and the last row of the list asks CDS Sesame (Simbad, NED, VizieR)
for the name as typed. Enter takes the highlighted row, else an exact local
match, else goes online. Sesame's answers, hits and misses alike, are kept
under the cache root (`director/sesame`), hits for ninety days and misses
for a day, so a name goes online once. A pick moves the target and the view
there without saving anything; **Undo** beside the notice puts the previous
target back, and **Restore saved framing** drops every change since the
last save. The rectangle and the
mosaic grid are drawn in the browser with the same tangent-plane geometry the
server applies when it activates, so they follow the pointer at once; a
fixture shared between the core's tests and the browser's keeps the two in
step. Chips on the sky switch the layer:
the DSS2 color plates N.I.N.A. starts from, and the narrowband surveys
(Finkbeiner H-alpha and the Northern Sky Narrowband Survey's H-alpha, O III,
SHO, and color layers); the **Survey** list under View contains every layer.
The layer is how the sky is shown, not part of the framing: picking one is
never an unsaved change, and this browser keeps it for every plan.
On a narrow stage, such as a phone's, the chips fold behind one chip that
shows the selected layer without covering the sky or scale. The rectangle shows
the **panel rig**'s field of view. PSF Guard selects the first rig that contains
the project and has known optics. It reads each rig's telescope and camera
settings from its images when it adds the rig. Choose another rig or type a
panel size. Drag the rectangle to move the target, drag its handle
to turn it, and drag the sky to look around; scroll to zoom. The camera angle
also takes a number, quarter turns, or the rig's fixed camera angle.
**Mosaic panels** lays out the shared framing's panels (see
[Mosaic panels](#mosaic-panels)); every panel is drawn and labeled.
Coordinates show five decimals of a degree and angles two;
the draft keeps every digit. **Rigs** has one card per rig, this plan's rigs
first. Each card shows a swatch in the color of the rig's outline on the
sky, its field and pixel scale, and its part: **Sets panel size**, **Shared
framing** or **Separate framing** with its grid and angle. On the planning
page, each rig has an **On** switch: rigs that shoot the plan are listed under
**On**, the rest under **Off**, and several can be on. Turning a rig on
frames the plan with it, and clicking an on rig's heading (swatch, name and
field) does the same: its field sets the shared framing's panel size, and its
card is highlighted. A shared mosaic of more than one panel keeps its panels
where they are: when the rig's field differs, its card asks first.
**Frame separately** gives the rig its own copy of the panels and leaves the
shared mosaic as it is, **Use its field** sizes the shared mosaic by the rig
anyway, and **Cancel** changes nothing. A rig on a shared mosaic of more than
one panel whose field is another size says **field differs** on its card, and
activation warns about it. **Shared framing** shows the rig its size
comes from and the size the rectangle uses; **Type a size** sets one by
hand instead, starting from that rig's, and **Use current field** appears
when the rig's field has changed since it was picked. When the rig that
sets the size is turned off, here or elsewhere, the first rig that is on,
knows its optics and shoots the shared framing takes over, one with the same
field first; with none, or when it would give a mosaic of more than one panel
another size, the size stays and the line notes that its rig is off. **Outline** draws its field on the sky, labeled
in small text. A locked shot panel is drawn where and how its frames were taken, whatever rig frames the plan.
So on a plan page, while the shared framing has one, every rig that is on and did not shoot it is outlined
without being ticked by hand: at the shot center and angle, where activation keeps the target. Unticking its
**Outline** box hides it until you leave the page; nothing is saved. **Frame separately** gives it panels, a camera angle and a panel size of its own, edited
in its card: while the card's editor is open, **Mosaic panels** and the sky work on its
panels with the same tools as the shared framing's, in the rig's color, and the shared
framing stays in sight, plain. A separate framing follows the shared center until it is dragged,
typed or moved to the view center; **Shared center** puts it back in step.
**Use shared** drops it. The separate framing of a rig that is off, or no
longer listed, is drawn dim and stays where it is; one whose rig is gone has
no card, so it is listed under **Rigs** with **Remove**. When every rig that is on frames separately, no
rig shoots the shared framing, so its rectangle is hidden and activation
plans no target for it. **Center view on target** pans the sky without
moving the target. **Set target to view center** changes the planned
coordinates to the center of the view. **Use catalog target** restores
the name, coordinates and angle from the catalog. **Save
framing** keeps a draft on the project; a draft saved elsewhere since you
loaded is refused until you reload. A value the server would refuse (a
panel side outside 0.01° to 30°, a mosaic wider than 30°) is marked at its
field with the reason, and the save waits until it is fixed. Saving leaves
the view where it is, and an edit typed while the save was out stays an
unsaved edit. A reload that fails keeps the framing on screen under a line
that offers to try again. Angles are kept in 0° to 360°, rounded to a
billionth of a degree, so a quarter turn and back is no change. Survey imagery is attributed below the
view and is a composition aid, not pointing evidence.

### Mosaic panels

A framing's panels are placed one by one. Each has an id that never changes
(`r1c2` for a panel a grid made, `p5` for one added since), its place beside
the framing's center along the camera's axes, and a lock. A grid is one way
to make them: while no panel is locked, a grid shows **Rows**, **Columns**
and **Overlap**, and changing them lays the grid out again. Panels placed
otherwise show **Minimum overlap** instead, and **Lay out as a grid
instead** offers to start again.

- **Locked panels stay where they are.** A panel whose target has frames
  starts locked by them: it is drawn solid with a padlock and the panel list
  gives its frames. **Unlock** frees it, and it stays unlocked: the view
  does not lock it again. Moved more than a quarter of a panel, or turned
  more than a degree, it gets a new target at activation, and its frames
  stay with the old one at the angle they were shot. **Lock**
  holds any chosen panel the same way. While a panel is locked, the
  target's center, camera angle and search wait, and so does the panel size
  while a planned locked panel sits off the center, since each would move it.
  A rig framed on its own that follows the shared center or angle holds them
  the same way while it has a locked panel, and its editor keeps its own
  center, angle and size still for its own. The server refuses a save that
  would move one (`422`, naming the panels and saying to unlock them first).
  A panel moved here before its frames were known goes back to its saved
  place when they are, and the note says so.
- **Shot panels are drawn as shot.** A locked panel with frames is drawn
  where its frames say it was taken, with the field and angle they were shot
  with, not with the camera the plan uses now; new panels use the rig's
  current field. Fresh plate solves of the frames speak first, then their
  FITS headers or rotator readings, then the target as planned. The sky
  shows each panel's name, small, only when the mosaic has more than one
  panel. Only the server reads frames, so
  on every save it writes each locked panel's shot geometry from them itself,
  whatever the browser sent. The view reads the panels again after each
  save, after a refused one, and on Reload, so a reading that moved on with
  a new frame never blocks a save.
- **Plan a shot panel at the angle it was shot at.** When a locked
  panel's frames were shot more than a degree from the angle its target is
  planned at, the chosen panel shows both angles. Sequence grades a frame
  more than 5° from the planned angle as **Rotation off plan**. Click
  **Plan at the shot angle**, save, and activate: activation sets the same
  target's angle to the angle the frames were shot at, taken modulo a half
  turn so a meridian flip keeps the plan's side, and the activation preview
  lists the change. The frames stay with the target, its exposure plans do
  not change, and later activations keep the target at the frames' angle.
  Sequence then compares the frames with the new angle. A frame already
  rejected for Rotation off plan stays rejected until you grade it again.
  Unlocking the panel turns the setting off.
- **Name the panels.** A panel is called by its id until you give it a
  name. See [Name mosaic panels](#name-mosaic-panels).
- **Add panels** beside the chosen panel or round the whole mosaic. The pad's
  N, E, S and W (and the diagonals) are sky directions: each adds on the
  panel side that faces nearest that way at this camera angle. Whole mosaic
  adds a panel at the end of every row or column that way. **Ring around**
  surrounds the mosaic; **Fill holes** fills the gaps of panels on one
  lattice. New panels go in at the minimum overlap or the overlap set beside
  the pad, against a shot panel's real edges.
- **Choose a panel** by clicking it on the sky or in the list. A + on each
  side and corner adds a panel there, and its overlaps with its neighbors
  are shaded with their share. The panel editor gives its camera angle here.
- **Turn a panel** on its own by dragging the handle past its top edge,
  with `[` and `]`, or by typing a **Turn**; **Framing angle** puts it back.
  A turn settles on the framing's angle, a neighbor's, or a shot panel's
  within 2°. A turn that leaves the overlap short springs back like a drop;
  Alt, or **Turn anyway** in the note, turns it anyway. Planning always sets each panel's angle, whatever turns
  the rig's camera: a rotator, a camera turned by hand, or a fixed one. How
  the rig reaches the angle is the session's business, not the plan's.
- **Drag a panel** with **Panel** selected among the sky's drag modes.
  With **Snap** on, the panel aligns with nearby panels or snaps to the
  minimum overlap beside a panel in the same row or column, including rotated
  panels. If a drop would leave too little overlap, a gap or an isolated panel,
  the panel returns to its previous position and the view explains why. Hold
  Alt (Option) while dropping, or press **Place anyway** in the note, to keep
  the panel there. Turn **Snap** off beside the drag modes to drag and turn
  freely: the panel stays where you drop it, and the mosaic lists any overlap
  problems. Such a panel is dashed in the
  warning color and listed under the panels. A locked panel does not move;
  dragging it looks around. One finger or pen drags at a time; a canceled
  touch, Escape, or a lost release puts the panel back. On a phone or a small
  stage the handles are drawn larger and take a press within a fingertip.
- **Keys**, with a panel chosen and the sky focused: arrows nudge it 1% of a
  panel (Shift, 10%), `[` and `]` turn it a degree (Shift, 10°), L locks or
  unlocks it, Delete removes it, Escape lets go. `[`, `]` and L go by the
  key's place, so every keyboard layout has them. Ctrl+Z and Ctrl+Shift+Z
  undo and redo panel edits, moves and turns alike, as do the buttons beside
  the list. A key pressed on a button over the sky is that button's. Discard,
  **Restore saved framing** and a framing saved elsewhere start the undo
  history afresh.

Overlap is read between two panels' outlines in the camera's frame: how much
of a side they share across their seam, of the larger panel's side. Two
panels side by side should share at least the minimum; turning the whole
mosaic never changes an overlap. Each panel is shot at its own camera angle:
the framing's, plus its own turn, plus north's lean at its center (about
Δα · sin δ, 2.6° three degrees east at +60°), so its edges run where the
framing drew them. With rigs framed on their own, gaps, lone panels and
groups apart are read across every framing on the sky: the shared one while
a rig shoots it, and the own framing of each rig that is on. A rig's own
panels need not touch where another framing covers the sky between them. A
seam between two framings' panels needs the larger of their two minimum
overlaps, counted on the smaller panel, as stitching needs; below it the seam
is a thin overlap. Groups that never meet are said beside any other issue. The panel
list gives another framing's panel with its rig's name, or `shared`, before
its id. The rules, the stored shape and the migrations are in the
[design record](design/flexible-mosaics.md).

#### Name mosaic panels

Target Scheduler shows a panel's name after the target's name: the panel
`Core` of the target `M31` is the target `M31 Core`. N.I.N.A. writes the
target's name into the names of the frames it saves. A panel without a name
is called by its id, so its target is `M31 r1c2`. The id itself never
changes, and the plan, the frames and the stacks stay with the panel
whatever it is called.

To name every panel at once, choose a way under **Panel names** in the
panel list:

| Panel names | What each panel is called |
|---|---|
| **Panel id (r1c2)** | Its id: `r1c2` for a panel a grid made, `p5` for one added since. |
| **Numbered (Panel 1)** | `Panel 1`, `Panel 2` and so on, as N.I.N.A.'s framing assistant names them. |
| **Lettered (A)** | `A`, `B`, `C` and so on; `AA` follows `Z`. |
| **Your own pattern** | What you type in **Pattern**. `{n}` becomes the panel's number and `{a}` its letter: `P{n}` gives `P1`, `P2`, and `Tile {a}` gives `Tile A`, `Tile B`. The first three names the pattern makes are shown below the field while you type. Press Enter to rename the panels. |

Panels are counted row by row from the top left, as the panel list shows
them. A panel you add later takes the next number or letter after the
highest one in use, so the other panels keep their names. Choosing another
way renames every panel. If you typed any of the names yourself, the list
shows them and asks before replacing them: **Rename every panel** goes
ahead and **Keep the names** leaves them. Undo puts the names back. A grid laid out again with other rows or columns is named
from the top left again.

A row added on the north side, or a column on the east side, is numbered
after the panels that were there, so the numbers no longer start at the top
left. **Rename in order** then appears beside **Panel names**. Click it to
number the panels row by row from the top left again. Names you typed
yourself stay as they are.

To name one panel, choose it and type a **Name**, then press Enter. Empty
the field to call the panel by its id again. A name has up to 40
characters, none of `\ / : * ? " < >` or `|` (a file name cannot hold
them), and no two panels of one framing may be called the same. The
chosen panel's id is shown beside its name. On the sky, a name too long for
its panel is cut short; hover over it to read all of it.

Panel names are stored with the plan (meta schema 39). After this release
opens the planning store, a PSF Guard older than it cannot open the store.

Names take effect in Target Scheduler at the next activation:

- A new target takes its panel's name.
- A target that already exists is renamed when its panel has a name. The
  activation preview lists it as `update` with "renamed from" and the old
  name. Frames already shot keep their file names, and N.I.N.A. saves
  later frames under the new name.
- A target whose panel has no name keeps the name it has, so a name typed
  in Target Scheduler stays. Choosing **Panel id** therefore does not
  rename targets back.

A framing with one panel gives its target the target's name alone.

##### Names from Target Scheduler

A plan made from a Target Scheduler project starts with the names its
targets have. When every target's name starts with the same words and
then adds its own, the shared words are the plan's target and the rest is
the panel's name: `M31 Panel 1` to `M31 Panel 4`, as N.I.N.A.'s framing
assistant names a mosaic, become the panels `Panel 1` to `Panel 4` of
`M31`, and **Panel names** shows **Numbered**. `M31 Core` and
`M31 West wing` become `Core` and `West wing`. Activation writes the names
the targets already have, so it renames nothing. A plan that still follows
its Target Scheduler project reads the names again whenever the project
changes, so a target renamed in Target Scheduler renames its panel.
**Panel names** follows the renamed targets too: after `M31 Panel 1` and
`M31 Panel 2` become `M31 A` and `M31 B`, it shows **Lettered**, and the
next panel you add is `C`. When the new names share no pattern, such as
`M31 Core` and `M31 West wing`, a panel you add has no name until you type
one.

The names are read only when the targets form a grid and each name is the
shared words, one space, and a name a panel can have. Otherwise the panels
are called by their ids and the targets keep their names. A plan you have
already activated or changed keeps the panel names it has.

The Library calls a mosaic's panels the same way, from the targets' names
in the database: the panel choices, the Sequence cards and the Stacks grid
show `Core`, not `r1c1`. A panel whose target's name adds nothing of its
own, or only the panel's id, is shown by its id.

### Finished stacks on the sky

The framing view also draws the panels that have been shot. A panel is a
target an activation wrote, or, for a rig no activation reached, a target of
its linked Target Scheduler project: a plan taken in from Target Scheduler
that already matches it is never activated and still shows its stacks. For
each panel the view finds the stacks the Sky page and the stack preview jobs
publish for that target, one per color composition and one per filter, and
lays the chosen one on the sky where its plate solve puts it: the stack's
reference frame solve carried through the stack's orientation, so a color
or mono stack lands on its true position, not where the plan hoped.

The **Finished stacks** button among the sky layers, or the **Stacks** box
under the sky, turns the layer on and off; the setting is kept in this
browser. **Stack shown** picks which stack: **Best per panel** takes a
current color stack first, then the mono stack with the most integration;
a composition or a filter shows that stack on every panel that has one, and
is kept for the plan in this browser. The list under the picker gives every
panel with its rig, frames accepted against desired, and why its stack is
not drawn: none built yet, none of the picked kind, or built but not solved.
When the plan's projects are in a
[fused project](STACKING_PREVIEWS.md#fuse-a-plans-rigs), the picker also
lists its stacks, such as **Fused Ha**. A fused stack is drawn in place of the
panels' own, and the list links to the fused project.
Panels from different rigs are drawn side by side and never blended;
overlaps show seams and depth differences, which is the point. When the
framing has changed since the activation the list says so: the stacks stay
where their solves put them and the rectangles show the new plan.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/projects/{id}/mosaic` | Per panel, activated or from a linked project (a linked project's lone target is `r1c1` and targets on a grid are their cells, as the framing taken in from them names them; others keep their names): `panel_id`, `rig`, `catalog_slug`, `target_id`, `progress` (`desired`, `acquired`, `accepted` over its exposure plans), `status` of the best stack (`ready`, `unsolved`, `no_stack`, `missing_target`, `missing_catalog`), `stacks` (each with `key` such as `color:SHO` or `mono:Ha`, `label`, and `wcs` when solved; best first) and `preview`, the first of them. `measured` lists, per framing panel with frames that are not rejected, where they were shot: `framing_rig_id` (`null` for the shared framing), `panel_id`, `geometry` (`center`, `position_angle_degrees`, `size`, `source` and `size_source` each `solved`, `header` or `plan`, and `frames`) and `target_angle_degrees`, the angle the panel's target is planned at in the rig database, which Sequence grades the frames against (`null` when the database records none). `fused` lists each target of a fused project that uses the plan's projects: `fused_project` (its id), `name` and `stacks`, as a panel's. `activation_revision` is `null` before the first activation; `framing_stale` flags a framing saved since. |

### A mosaic as one view

Target Scheduler keeps a mosaic as one target per panel. When a project's
targets are one mosaic, the header's rig and target switcher offers it as
one more choice, such as **M31 mosaic (4 panels)**, beside **All targets**
and the single panels. The choice sets `mosaic=1` next to `db` and
`project`, so a reload or a shared link opens the same view.

- **Images** groups the frames under their panels, row by row from the top.
  Each panel's first group carries its heading: the target's name
  (`M31 Panel 2`) when it says what the panel is called, else the panel's
  id and the target's name (`r1c2 · North field`). The grouping mode still
  splits frames within each panel. Arrow keys,
  Space and Shift selection run across panels as across any groups.
- **Sequence** lists every panel's frames in capture order, each card labeled
  with its panel's name (`Panel 2`, or its id such as `r1c2` when the
  target's name gives none), with a filter choice and a button that opens
  each panel's own sequence. Quality scores stay per panel.
- **Stacks** shows the individual panel previews and places solved stacks on
  the sky. Choose **Build stacks** to [integrate the mosaic](STACKING_PREVIEWS.md#build-a-mosaic)
  into one FITS file per channel. Grading and calibration stay per panel.

The panels come from Director's record when it activated the project: the
rig database's `psf_guard_director_target` rows give each target's panel. A
grid's panels (`r{row}c{column}`) sit in their cells; panels placed one by
one, and an old target a moved panel left behind, sit in the rows and
columns their targets' coordinates fall on, with gaps where no panel is.
Without that record, PSF Guard looks for a grid in the targets' coordinates
and rotation. The grid can have empty cells if the occupied cells connect
along their edges, as in an L. Target names do not determine membership.
Importing a rectangular framing draft still requires a complete grid.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/api/db/{db}/projects/{id}/mosaic` | `mosaic`: `null` when the project is not a mosaic, else its `name`, `source` (`director` or `inferred`), `rows`, `columns` and `panels` row by row, each with `target_id`, `target_name`, `panel_id`, `panel_name` (what the target's name calls the panel, when the targets share a name and each adds its own; left out when that is only the panel's id), `row`, `column` and the latest stack `preview` with its `wcs` when solved. |

The imagery comes from the same HiPS surveys N.I.N.A.'s framing assistant
downloads, including the narrowband layers, fetched by the PSF Guard server
and cached under its cache directory. N.I.N.A.'s own framing cache lives on
the rig's Windows machine in `%LOCALAPPDATA%\NINA\FramingAssistantCache`
(`CacheInfo.xml` with `RA`, `Dec`, `FoVW`, `FoVH`, `Rotation`, `Source` and a
JPEG per entry); reusing it is planned through the Director plugin, which is
the process that can read that folder.

### Sky in view

![Seasonal sky visibility over the NSNS survey](screenshots/framing-season-014.jpg)

Heart Mosaic from askar107phq, November 17–December 17, 2026. The target is
in view on all 31 nights with a 30-minute minimum. The capture predates the
shorter overlay labels in 0.14; it shows the same visibility controls.

Framing covers the sky its rig cannot shoot, so you can see at once
whether a target, or the sky around it, is within reach. The overlay is
on until you switch it off.

- Sky in view on every night counted shows as it is. Sky in view on fewer
  nights is covered with gray, more heavily the fewer the nights. Sky
  never in view is covered whole and hatched with diagonal stripes. The
  survey picture, the stars, and the names stay visible under the cover,
  dimmed.
- A solid line marks the edge of the sky in view every night, and a
  dashed line the edge of the sky in view on at least one night. Short
  marks on each line point into the sky in view, so the lines can be read
  without the cover or its color.
- **Year** is different, because over a year only the sky round the pole
  is in view every night. In **Year** the clear sky is the sky in view on
  at least 7 nights of the year, in total and not in a row: the sky the
  rig can shoot at all. The solid line is the edge of that sky. Sky in
  view on 1 to 6 nights is partly covered, more heavily the fewer the
  nights, and sky never in view is covered whole and hatched.
- The **Sky in view** group, under **Target** beside the stage, shows the
  rig it is drawn for and states
  where the target stands: "The target is in view on all of the 31 nights
  counted.", "The target is in view on 12 of the 31 nights counted." or
  "The target is never in view on the 31 nights counted." PSF Guard counts
  those nights for the target's own position, so the words agree with the
  lines. It counts them once the target rests: while you drag the target
  or type its position, the last words stay, dimmed.
- When the rig frames the target on a center of its own (**Frame
  separately**), the words are about that framing: "RedCat 61's own
  framing is in view on all of the 31 nights counted."
- When the target is not in view every night, a note on the stage says so
  in a few words: **Target never in view** or **Target not in view every
  night**. In **Year** the note appears only when the target is in view
  on fewer than 7 nights: **Target never in view** or **Target in view
  under a week a year**. Zoomed in on a target the whole stage is usually covered or
  clear, and the note and the group tell you which without zooming out.
- When the middle of the stage is more than a degree from the target, the
  group also states where that sky stands, and the stage shows **This sky
  is never in view** or **This sky is not in view every night** (in
  **Year**, **This sky is in view under a week a year**).

To switch the overlay off or on, click **Sky in view** (the eye) among the
stage's layer buttons, or check **Show on the sky** in the group. PSF
Guard remembers the choice in this browser.

The overlay is drawn for the rig the **Visibility** panel shows; choose
another rig there. When that panel can time no rig, because none has a
location, the overlay uses the plan's first rig and explains what the rig
lacks.

To change what is counted, open **Time range and overlay key** in
the group:

1. Choose the time frame:
   - **Now** counts tonight and the 30 nights after it.
   - **Year** counts every night of the coming year, 365 nights, and
     leaves clear the sky in view on at least 7 of them. It shows
     everything the site can reach in any season. The server measures one
     night a week and works out the nights between from the measured
     nights.
   - **Season** shows 31 nights of that year at a time. Drag the **Time
     of year** slider, or focus it and press the arrow keys to move a
     week, Page Up or Page Down to move four weeks, and Home or End to go
     to either end. The text over the slider shows the first of the 31
     nights. The first position shows the same 31 nights as **Now**; the
     last ends with the year.

   All three start from tonight at the rig's site: the night under way,
   or, once its dark has ended, the night to come. In the morning that is
   the coming night, not the one that just ended.
2. Set how long a place must stay in view under **In view for**. The field
   starts at the rig's Target Scheduler minimum time (30 minutes unless
   you changed it). The overlay follows a new value when you stop typing,
   press Enter or leave the field. **Use rig's 30 min** restores the rig's
   value.

Under the controls, the group shows the rig, the minimum time, the nights
counted and the horizon used; the share of the sky and the declinations
inside each line; and a scale from **Never**, the shaded end, to
**Every night** (in **Year**, to **7 nights or more**).

A place is in view when the Sun is more than 12° below the horizon and the
place is above the rig's horizon and minimum altitude and below its maximum
altitude: the tests [Visibility](#visibility) and [Nights](#nights) use, on
the same five-minute samples. A place counts on a night when it stays in
view for the minimum time without a break. A tree that hides a place in
the middle of the night splits its time in two; the place counts only if
one part is long enough. The overlay always follows a custom horizon when
the rig or its Planning site has one, whether or not **Custom horizon** is
on in a plan's Scheduling limits. The rig's location, horizon and altitude
limits come from Rig setup; see [Sites and horizons](#sites-and-horizons).

In **Now**, sky near the Sun is in view on no night, so the dashed line
leaves out a band of right ascension. In **Year**, every right ascension
has its season: the dashed line runs along the southern limit (the
northern one, from a southern site).

**Year** measures 53 nights, one a week, and works out the six nights
between each two. From one night to the next the sky in view moves on by
about a degree of right ascension, while dusk, dawn and the length of the
dark change slowly. So PSF Guard counts a place as in view on a night
between two measured nights only when both measured nights have it in
view, each with the sky turned to that night. The result is an estimate,
and it errs toward too few nights:

- The solid line, round the sky in view on at least 7 nights, is within
  about 1° of the line that measuring every night would draw, and at
  most sites within a fifth of a degree. It errs inward: at the six sites
  it was checked on, no sky short of 7 nights was shown as clear.
- The cover and the words count at most two nights too many. They can
  count too few: about one night in the year on average, and up to 60 at
  a place right on the edge of the sky in view.
- At high latitudes, where the dark hours come and go within a few weeks,
  the count is lower still: about five nights too few on average at 70°
  north. The nights between a measured night with no dark and the next
  measured night with some are all counted as out of view.

**Now** measures every one of its nights and has no estimate.

**Season** uses the year's measured nights, so it has the same estimate.
Your browser adds up each position from one answer, so moving the slider
is immediate. In **Season**:

- The lines are drawn from the 2° grid the year is measured on, halfway
  between a grid point in view and one out of view. They are accurate to
  about 1° on top of the estimate, and rougher than the lines in **Now**
  and **Year**.
- The words read a place's nights from the same grid, on the side of each
  line the place is drawn on, so the words and the lines always agree.
- A month added up from weekly nights differs from the same month
  measured night by night. At most grid points the count is the same;
  along the edges of the sky in view it can be several nights lower. At
  high latitudes, in the weeks when the dark hours return, it can be
  lower over most of the sky: use **Now** for the coming month.
- If the year's nights cannot be read, the group says so. Reload the
  page, or choose **Year**.

When the rig has no location, the group shows "Choose a Planning site in
Rig setup." and **Open Rig setup** opens the rig's settings. On nights
when it never gets dark at the site nothing is in view; the group shows
how many of the nights are like that (in **Year** and **Season**, how many
of the measured nights).

Framing's widest view shows about 133° of sky, not all of it. Turn the
view to see the rest: drag with **Sky** chosen, or Shift-drag.

The picture Framing draws when a plan opens is automatic work: it waits
while a stack or another job you started runs. A picture you ask for in
the group, with another minimum time or with **Year** or **Season**, runs
as your own work.

The first time the server draws a time frame for a rig it measures the
whole sky for each night; it keeps the result, so the next look, or
another minimum time, is quicker. **Now** takes up to about a second and
**Year** up to about two seconds on a server with two cores. The overlay
is drawn again when the next night begins at the rig's site, and after
you save the rig's site, horizon, altitude limits or minimum time. The
requests are `POST /sky/visible-region` for the picture and
`POST /sky/visible-places` for the target and the middle of the stage.
**Season** asks once, for the year with its measured nights, and sends
nothing as the slider moves.

## Acquisition plan

The **Exposures** tab says what the project wants and how each rig shoots it.
An objective is one bandpass and purpose (faint detail or unsaturated stars)
with a goal in accepted hours or accepted frames per rig. Project precedence is
set in **Project priority**, not as a score on each objective. Add a rig
on the **Rigs** tab to have it take part: for every objective the editor picks the rig's first
exposure template whose filter resolves to that bandpass, and starts the
exposure length from the template's default, or from the rig's optics and sky
when the template has none. Hours become frames per rig through that exposure,
so a fast rig under bright skies shoots more short frames than a slow one under
dark skies for the same goal. Each rig can set its own goal for an objective in place of the
plan's, for a slower or faster rig. For an hours goal, a rig more than a
quarter away from f/5 is offered a suggestion that reaches f/5's depth, read as
signal per pixel going as one over the f-ratio squared: about 24 h at f/10 for a
6 h goal. A suggestion applies only when clicked, and **×** returns the rig to
the plan's goal. Activation and feasibility use each rig's own goal. Switching a goal between hours and frames keeps
the goal: the number is converted through the exposure of the first rig
shooting the objective, or the first rig's default for that band. A rig binds each objective to a template in its own database, or to one
from the shared **Exposure templates** library (below), which activation
writes into the database for it. A rig with neither for a bandpass sits that
one out. When the framing is a mosaic, each rig's section has a
panel chooser: every panel by default, or the panels that rig alone should
shoot, so a wide rig can take the whole field while a long-focus rig takes
one corner. A **Coverage** box lists any objective and panel no rig covers.
Each rig's row totals its planned frames and hours across the panels it owns.
**Save plan** keeps the draft on the global project with the same reload rule
as framing. Feasibility by night and activation into rig databases follow.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/templates` | The exposure template library: Director's own templates, each with `id`, `revision`, `name`, `filter_name`, `gain`, `offset`, `bin`, `readout_mode`, `default_exposure_seconds` and the `bandpass` its filter resolves to. |
| PUT | `/templates/{id}` | Save a library template; the body is the whole template and its `revision` is the one read, 0 for a new one. `409` on a stale revision. Open to every server, like plan drafts. |
| DELETE | `/templates/{id}?revision=` | Remove a library template at the revision read. Plans that chose it keep their copy of its settings. |
| GET | `/catalogs/{slug}/templates` | Every Target Scheduler exposure template in the database, across profiles, with the `bandpass` its filter name resolves to (`id`, `name`, `kind`). Read only. `warnings` lists each template left out because its Moon avoidance is on with rules Director cannot plan with. |
| GET | `/projects/{id}/plan` | The project and its plan draft, or `plan: null`. |
| PUT | `/projects/{id}/plan` | The whole draft with `revision` set to the one read. `409` when it moved; `404` for an unknown project or rig. |

Filter names map to bandpasses in the shared core: `L`, `Lum` and `Clear` are
`luminance`; `Ha`, `H-alpha` and `Ha 3nm` are `h_alpha`; `OIII` and `O3` are
`oiii`; a name the core does not know becomes its own bandpass rather than
being folded into a neighbor. Default exposures also come from the core:
120 s broadband and 300 s narrowband at f/5 under Bortle 4 to 5 skies, longer
for slower optics and darker skies, shorter under bright skies, rounded to a
common length. Typed models: [bandpass](../crates/director/core/src/bandpass.rs)
and [plan](../crates/director/meta/src/plan.rs).

### Follow a comet

A plan can follow a comet. Type the comet's name or designation in the
target search, such as "Lemmon" or "C/2025 A6", and choose the row marked
**comet**. The search lists comets from Seiza's minor-body catalog with the
brightest first, at their position now; install the catalog under
**Settings › Seiza catalogs**. The plan takes the comet's name, and the
framing starts where the comet is now.

A plan named for a comet is a comet plan:

- **Rigs.** Only a rig run by the Director plugin can follow a comet.
  Activation refuses a rig whose mode is Target Scheduler, because Target
  Scheduler points at a fixed position. To shoot the comet with that rig,
  choose **Director** under **Mode** in Rig setup and pair the plugin.
- **Framing.** Choose a field of view. In **Comet framing**, choose
  **Left**, **Up**, **Right** or **Down** to aim the estimated tail toward
  that edge. This places the nucleus a quarter of the frame toward the
  opposite edge. The estimate points away from the Sun at planning time.
  A dust tail can curve, and the saved camera angle stays fixed.
- **Manual adjustments.** Set the nucleus offsets as percentages of frame
  width and height. For example, horizontal −20 and vertical 10 place the
  nucleus left of center and slightly above it. **Center nucleus** resets
  both offsets and keeps the camera angle. Set **Camera angle** in degrees
  east of north or use the rotation handle. Without a rotator, turn the
  camera by hand. For a mosaic, move its panels on the map. Save and
  activate the plan to send the new framing to the rig.
- **Program.** Each program pull gives the camera a track with the saved
  panel offset from the comet every 15 minutes for 24 hours. The plugin points at
  the track's position when it slews. Between slews the mount tracks the
  stars, so the comet drifts across the frame; the comet stack lines it up
  again. When the comet has moved 3 arcminutes from where the plugin last
  centered, the plugin centers on it again before the next exposure. A
  moving target needs **Slew and center** set to Director defaults in the
  Director Session.
- **When to image.** Director follows the track when checking altitude,
  the local horizon, meridian avoidance and distance from the Moon. It
  checks that the whole exposure and its overhead fit. It uses the comet's
  current altitude when ranking targets.
- **Plugin version.** A Director plugin too old to follow a comet gets no
  program while a comet plan is active on its rig; its status explains that
  the plugin needs an update.
- **Feasibility.** The visibility curve follows the comet throughout the
  night and includes the camera offset and rotation as you edit them.
  For a mosaic the estimate uses the grid center. Each panel follows its
  own offset during capture.
- **Exposure length.** When the comet moves a pixel or more during a rig's
  longest exposure, activation warns and gives the longest exposure that
  keeps the nucleus within a pixel. A rig needs its optics in Rig setup for
  this check.

Positions are as seen from Earth's center. From a site, a comet half an
astronomical unit away sits up to about 18 arcseconds off, which slew and
center corrects. A target that is not named for a comet can still be marked
as one on the Stacks page for stacking; activation does not treat it as a
comet plan. To stack the frames on the comet, see
[Comets in stack previews](STACKING_PREVIEWS.md#comets).

## Exposure template library

Open **Settings → Presets → Exposure templates** to compare filters,
exposures, dither intervals and camera settings. Choose **New template**
or click **Edit** beside an existing template. Enter the filter name as
it appears on the rig. Open **Moon** to set Moon avoidance or a
[moonlight limit](#limit-what-moonlight-costs). Click
**Save** to save that template or **Undo** to restore its saved values.

Use **Copy from** to copy a rig's templates into the library. When you
activate a plan that uses a library template, PSF Guard adds it to the
rig's database if needed. Removing a library template leaves existing
plans with their copy of its settings.

### Dither each filter at its own interval

Under **Dithering**, choose **Every N frames** and enter the number of
frames between dithers. For example, enter 5 for luminance and 1 for
H-alpha. Choose **Off** to disable dithering for that filter. **Use
default** follows the project interval in Target Scheduler or the
session interval when Director dithers.

Activation writes the interval into the template it adds to a rig's
database. A plan whose template sets an interval uses only a rig template
with the same interval, so a rig template with another interval is left as
it is. Change a rig's own template under
[Rig exposure templates](#rig-exposure-templates).

Director reads each rig template's interval when it builds the rig's
program. When the Director Session dithers, each exposure uses its
template's interval, and the session's interval applies to templates
without one. When the N.I.N.A. sequence dithers instead, Director sends no
template intervals and the sequence keeps its own. Director counts
exposures for each filter separately. A new target starts every count again,
and a dither starts the count of the filter it precedes. Night forecasts
count dithers the same way.

Activation first merges the templates a rig's database repeats: templates
in one profile with the same name and filter and every other setting equal.
Each copy's exposure plans move to the template most plans use, and the copy
is deleted. The preview lists each copy as **Merged** under **Exposure
templates**.

## Rig exposure templates

**Rig setup › Target Scheduler templates** lists the Target Scheduler exposure
templates in the rig's database, for every N.I.N.A. profile in it, with the
number of exposure plans that use each. Use it to adjust what Target
Scheduler runs without opening N.I.N.A.

1. Click **Edit** beside a template to change its name, exposure or
   camera settings. Leave gain, offset or readout mode blank to use the
   camera default.
2. Open **Moon and twilight** to change twilight, maximum humidity,
   dithering or [Moon avoidance](#exposure-moon-rules). A maximum humidity
   of 0 disables the humidity limit. Under **Dithering**, **Use default**
   follows the project's setting.
3. Click **Save** to update the template or **Undo** to discard the edits.

A change applies to every exposure plan that uses the template, in every
project. The rig receives it with its next sync, like other Target Scheduler
edits. The filter cannot change, because the template's exposure plans and
frames use it.

A plan that uses a template from the exposure template library keeps the
library's Moon settings. When activation finds that the rig's template no
longer has them, it uses or creates a template that does. To change Moon
settings for such a plan, change them in the library.

A change to the camera settings or default exposure marks each Director
plan that uses the template as changed since its last activation, until you
activate it again.

Unsaved changes stay when you switch Rig setup tabs, and Settings asks
before closing over them. Moon fields are checked only while Moon avoidance
is on, since Target Scheduler ignores them otherwise. An older Target
Scheduler database may lack a setting, such as the twilight offset; the tab
then shows its default and refuses a change to it until Target Scheduler is
updated in N.I.N.A.

### Delete a template

Click the trash can in a template's row, then confirm. The button is
disabled while any exposure plan uses the template; change those plans to
another template, or delete them, first.

PSF Guard records the deletion, so the rig's next push from N.I.N.A. does
not bring the template back. Syncs carry the deletion:

- The N.I.N.A. Sync plugin deletes the template in Target Scheduler at its
  next **Pull planning**. This needs a Sync plugin release with deleted
  template support; an older plugin leaves the template there.
- A PSF Guard catalog that syncs with this one deletes its copy.

Where an exposure plan still uses the template, a sync keeps it, and the
sync log shows how many plans use it. When a plan from the rig starts using a template deleted
here, the next sync brings the template back here, since the plan needs it.

A template without a GUID, which an older Target Scheduler can leave, is
deleted only here, because other catalogs cannot match it. The
confirmation warns you before you delete it.

Saving and deleting need an editor's account. A read-only viewer sees the
templates without edits. Over the API,
`GET /api/db/{db_id}/exposure-templates` lists the templates,
`PUT /api/db/{db_id}/exposure-templates/{id}` saves one, and
`DELETE /api/db/{db_id}/exposure-templates/{id}` deletes one (409 while an
exposure plan uses it).

## Activation

### The activation dialog

The preview builds itself. Opening the dialog starts it, and it runs again
300 ms after an input stops changing: the collaboration assignments chosen
in the dialog, or a newer saved plan or framing. Only one preview runs at a
time; an answer for inputs that have since changed is dropped, and nothing
polls. The preview is busy while it runs and stays in place, dimmed, and a
status line says **Previewing…**, **Preview ready** or **Preview failed**,
with **Refresh** to try a failed one again. Beside a disabled **Activate**,
a line says why it waits.

A plan the server cannot activate yet (no framing saved, or no panel rig or
panel size) is not a failure: the status line says what to do first, with
**Open Framing** when the framing is what it lacks, and no Refresh. The
header then says **Can't activate yet** with the same reason in place of
**Preview activation…**, and the bar at the top does not ask.

The preview runs on an in-memory copy of each rig's planning tables, as the
header's check does, so it never waits for N.I.N.A. or holds a rig
database's lock, and never queues behind discovery or adoption. It first
opens the file for writing, without locking it, so a database **Activate**
could not write is said in the preview too. A busy metadata store (`503`)
gets one more try after a moment.

**Activate** writes the rig databases. It is enabled only while the preview
on screen is for the current inputs. It runs the same work again on each rig
database itself, holding the database's write lock from its first read to
its commit, and commits only when that reaches the preview's digest. When
something changed between the preview and **Activate**, nothing is written:
the dialog says what differs, such as "Changed since the preview: the saved
plan (revision 3 → 4) and ultracat131's rows", or a rig's own reason, such
as a database that stayed locked. It then previews once more by itself;
**Activate** stays off until that preview lands. Closing the dialog while
**Activate** runs still refreshes the header, the bar and the Library when
it lands.

The preview reads the saved plan, so unsaved edits come first. The dialog
never saves them unasked: it says which sections have unsaved changes and
offers **Save and preview…**. This saves the edits and shows the changes
for each rig. Click **Activate** to apply them.

### What activation does

The plan decides which Target Scheduler exposure plans run in each rig's
linked project:

1. **The plan turns plans on and off.** Every plan the plan has is written
   and switched on, and one that was off is turned on. A plan already in
   Target Scheduler on the same target, with the same template settings and
   exposure length, is taken over in place, frames kept, never doubled.
2. **Identical rows are summed.** Two or more of a rig's objectives that
   come to the same target, template settings (filter, gain, offset,
   binning, readout mode) and exposure length get one plan, asking for the
   sum of their frames (an hours goal counts in frames at that length). Each
   objective is recorded against it, so progress shows it under each, marked
   shared, and counts it once in the rig's total.
3. **Any difference makes a plan of its own**: another exposure length or
   any other template setting.
4. **What the plan does not account for is turned off**: any plan on any of
   the project's targets that no row of the plan writes, whether another
   length of a filter the plan shoots or a filter it does not have at all
   (an SII plan made in N.I.N.A. when the plan has no SII). It stays in
   Target Scheduler with its frames and counts, switched off. To keep one,
   **Take Target Scheduler's values** first, which brings it into the plan,
   or add it to the plan.
5. **The preview says what happens and the end result.** Each rig's block
   starts with **After activation, Target Scheduler shoots**: every plan that
   will run, with its target, template, length, frames asked for and taken,
   and the objectives a summed one serves. Then **Turns off**, each plan with
   its frames and why ("not in the plan", "replaced by Ha · 300 s"), and
   **Turns on**, plans that were off and come back. After **Activate** the
   same blocks show what was done. A rig is **activated** only when the plans
   running there are exactly what the plan would write.

### What it writes

**Activation**, below Plan, pushes the framing and plan into each participating
rig's database, the same rows Target Scheduler and the Director plugin read:

- one Target Scheduler project per rig, named after the global project, in
  the Active state, marked as a mosaic when there is more than one panel, with
  the plan's [scheduling limits](#scheduling-limits). See
  [Which N.I.N.A. profile a project uses](#which-nina-profile-a-project-uses);
- one target per panel the rig owns, named after the target with the panel's
  name appended for mosaics (its id when it has no name; see
  [Name mosaic panels](#name-mosaic-panels)), at the panel center with its
  own camera angle:
  the framing's (the rig's own when it is framed on its own), plus the
  panel's turn, plus north's lean at its center. A locked panel with frames
  keeps its target's place and rotation (`unchanged`, "kept where its frames
  were shot"), and a target with frames shot at the framing's angle before
  panels took north's lean keeps that angle. Every rig gets the same angles,
  rotator or not. The preview gives each angle and what it is made of.
  A target the project already has (imported from Target Scheduler, or made
  by hand) is taken over rather than doubled: the one with the panel's name,
  else the one at the panel's place, else, for a single-panel framing, the
  project's only target not yet owned by a panel. The preview lists these as
  `adopt` with where they move, or `unchanged` when one already sits at the
  panel. A target whose panel was given a name is renamed to it, an owned
  target as `update` and one taken over as `adopt`, each with "renamed
  from" and the old name; a target whose panel has no name keeps its name;
- one exposure plan per panel for each of the rig's objectives, or for
  several objectives that come to the same plan (rule 2), bound to the chosen template
  (or one matching its settings, created if needed; a library template is created under the library's own GUID, so every rig database carries the same one), with `desired` set to the
  frames that objective needs at that rig's exposure length. A plan the
  target already has for the same work is taken over rather than doubled:
  one no activation owns, on the resolved template, else on a template with
  the same filter, gain, offset, binning and readout mode, at the same
  exposure length either way (a plan left at the template's default exposure
  counts at that default). Another exposure length gets a plan of its own,
  and the old plan is turned off (below). A taken-over plan keeps its
  `acquired` and `accepted` counts; its `desired`, template and enabled flag
  follow the plan, and the preview lists it as `adopt` with its row number
  and what changes, or as `unchanged` when it already holds the plan's
  values.
- every other plan in the project is turned off (rule 4). One that takes
  the same frames as a written plan (same filter, gain, offset, binning and
  readout mode) at another length is listed as replaced: for example a
  G_120 plan when the plan's G objective moved to G_300 before the first
  activation. Its frames and settings stay; the preview lists it as
  `disable`, "replaced by …", or "not in the plan" for one on a filter the
  plan does not shoot. To keep both lengths running, take Target
  Scheduler's values (below), which brings each length in as an objective
  of its own, or give the plan an objective for each.

Rows are owned by GUID. A target or exposure plan activation would take over
but that has no GUID yet refuses the rig, which says which row and points at
**Fill in GUIDs**: a GUID made at activation would exist only in that copy of
the database, and skipping the row would make a twin of it.

The preview accounts for every exposure plan in the project: plans it adds
(`create`), takes over (`adopt`), changes (`update`, including turning one
on), turns off (`disable`) or leaves as they are (`unchanged`). Any action
but `unchanged` counts as a change. The plan shows **Activation needed** until
you apply those changes. A template activation creates is listed under `template`.
Each rig's report also carries `shoots`, the plans Target Scheduler runs
afterwards (row, target, template, filter, gain, offset, exposure, desired
and acquired frames, the objectives it serves, and whether it is turned on).

What a preview turns off is never folded away: the **Turns off** block is
open and in the warning color, with "To keep one, take Target Scheduler's
values or add it to the plan." The rig's line counts it ("Turns off 1 plan",
"Turns on 1 plan"), and when turning plans off is all an activation would
do there, the banner notes this: "Activation needed: turns off 1 plan in
ultracat131".

A plan an earlier activation made that nothing plans now is turned off
(`disable`, `enabled = 0`), so Target Scheduler stops taking it: its
objective turned off or removed, its band changed, its panel gone from the
framing or from the contribution's panels. Its frames and grades stay, and
its target stays. Work that comes back (a rig dropped and added again, an
objective made anew) takes those plans back, counts and all, instead of
adding twins.

A rig turned off in the plan, or no longer in it after an activation gave
it rows, has its Target Scheduler project set Inactive (`disable`), so the
scheduler stops taking it; its targets, exposure plans, frames and grades
stay as they are. Turning the rig on again sets the project Active. A project
already Inactive or Closed in Target Scheduler is left as the operator set
it, and stays that way when the rig comes back on. A rig that is off is
listed only when its project changes, and leaves the activation record's
rigs; the record keeps the projects it set Inactive (`inactive_rigs`), and
a remote rig's site gets those too. A rig an activation cannot
reach (its database not registered, no panel size, a refused row) keeps its
last record, so its rows stay accounted for and a later activation can still
turn it off.

A second activation updates the same rows in place: coordinates, angle,
exposure and desired counts change, names the operator edited stay, and
`acquired`, `accepted`, captured frames and grades are never touched. Panels
removed from the framing leave their targets behind rather than deleting data.

When the rows were changed in N.I.N.A. after an activation and they are the
ones to keep, a rig's block in the preview offers **Take Target Scheduler's
values** instead of overwriting them. It reads that rig's linked project the
way an import does and writes it into the saved plan:

- each exposure length of each band as its own part (an import makes one
  objective per band; a take makes one per length): it lands on the rig's
  part at the same length, else on another of its parts in that band
  (taking the template and length), else on an objective of that band
  other rigs shoot, else on a new objective, for unsaturated stars if it is
  the shorter of two. So an exposure plan made in N.I.N.A., such as L 30 s
  beside the plan's L 300 s, joins the plan and the next activation keeps it
  instead of turning it off;
- each part's frames: the objective's goal where only this rig shoots it,
  else this rig's own goal. Goals compare by the frames they come to at the
  rig's exposure length, so six hours of 300 s frames and 72 frames are the
  same;
- which parts are on: a part of the rig's that no exposure plan lands on is
  turned off for the rig, unless some exposure plan used a template
  Director cannot read, when none is;
- the framing, when the project's targets moved by more than 1″ and no other
  rig uses the same layout: the rig's own framing if it has one, else the
  shared one. A single panel can sit anywhere; a grid moved by hand is
  matched as near as a grid allows, and an activation then lines its targets
  up.

What the plan has no place for stays as Target Scheduler has it, and the preview lists it:
a Draft project (an activation makes it Active) and targets turned off (an
activation turns them on). Both drafts save together under the revisions the
preview saw; a save since refuses, and the preview runs again on what is now
saved.

Before asking for an activation the page runs the same activation on an
in-memory copy of each rig's planning tables (`GET /activation/check`), so
it never locks N.I.N.A.'s database. It runs the check whenever the plan
shoots something, whatever the activation record says: the record can lag
rows that already match, and rows can differ under a record that has the
saved plan. A rig whose rows would all read `unchanged` is activated: the
plans running there are exactly what the plan would write. Any other action
asks for an activation. An `update` of an
exposure plan says what changes, such as `desired 100 → 150` or
`exposure 120 s → 300 s`. The check writes nothing, so it does not wait
for the turn at the rig databases that discovery, adoption, previews and
activations take one at a time: opening a plan never queues behind them.
A panel keeps its id wherever it moves, and adding panels moves none of the
others. A panel the layout moves, turns or resizes still lands on other
sky, so a panel that moves by more than a quarter of its
size and already has frames gets a new target at its new place; the old
target keeps its frames and its plans are turned off. One without frames
moves in place. Taking over a target writes J2000 coordinates and switches
it on, since the program serves only those; a linked project still in Draft
goes Active on its first activation, and every project change is listed.
Rows added to an existing project go under that project's N.I.N.A. profile,
and a template is bound by its GUID first; its id is trusted only when the
row still has the chosen settings, since Target Scheduler can reuse ids.
The preview digest leaves out the frame counts the preview quotes, so a
frame saved between Preview and Apply does not refuse the Apply; it covers
each rig's profile revision, since a rig's field sizes the panels.
PSF Guard remembers which rows it owns in three tables it adds to the rig
database, `psf_guard_director_project`, `psf_guard_director_target` and
`psf_guard_director_plan`, keyed by the rows' GUIDs; Target Scheduler and Sync
ignore them. A newly created project is linked to the global project in the
meta store, so it appears under Project planning links at once.

The preview shows, per rig database, what would be created,
updated or left alone, lists any objective and panel no rig covers and any
panels short of the minimum overlap or leaving sky uncovered across every
framing that rigs shoot, a rig's own panels under its name (a warning, never
a refusal), and gives
any reason a rig is skipped: no registered database on this server, a Target
Scheduler schema older than 22, or a database that cannot be opened or
written. On **Activate**, each rig database waits
up to a minute for its write lock, as every other writer on the server does,
since N.I.N.A. and a directory refresh can hold the file that long; the
preview, on its copy, never waits. A plan saved
before duplicates were refused may hold two contributions for one rig and
objective; the first counts.
**Activate** carries the preview digest and is refused when the framing, plan
or database changed in between: it answers `409` with the report it reached
on the databases themselves, and the dialog previews again by itself. The
activation record is checked before any rig
database commits, so a record too large to keep refuses the Apply with
nothing written. Each rig database then commits on its own: one whose commit
fails says so in its row and keeps what the last activation knew of it, and
the rest are applied and recorded. Preview and Apply read the metadata store
on a read connection and take its one writer only to record the result, so
check-ins, program pulls and saves never wait behind rig databases. A rig
whose plugin has not yet reported its camera still gets its rows; the Target
Scheduler plugin can run them until Director acquisition arrives.

### Which N.I.N.A. profile a project uses

You can activate a plan on a new rig before it has any images. Only N.I.N.A.
knows which profile is open, so the Sync plugin chooses the profile when it
writes the project:

- **Rig paired with the Sync plugin:** A new project waits under PSF Guard's own
  profile, `00000000-0000-4000-8000-505346475244`. On its next pull, the plugin
  writes the project into the profile N.I.N.A. has open. It uses a template that
  profile already has when the filter, gain, offset, binning and readout mode
  match.
- **Rig with no profile and no plugin yet:** The project waits the same way.
  Pair the Sync plugin, and its next pull adds the project to N.I.N.A.
- **Database N.I.N.A. reads directly:** A new project uses the profile Director
  plans for, described next.

Director plans and reads scheduling limits for one profile per rig database:

1. The profile a paired plugin last reported, when the database already has
   projects, templates or preferences in it. The plugin reports its profile
   when you pair it and whenever its star-detection settings change. When you
   pair a profile with another database, it stops counting for the old one.
2. Otherwise, the profile with the most projects.
3. Then the database's only preference row, then the templates' profile.

The schedule view warns when it leaves out projects of another profile. Pair
each N.I.N.A. profile with its own PSF Guard database, for example one with the
reducer and one without it. The plugin then sends each database only its own
profile's projects.

A project keeps its profile once it has one. Open the profile you want before
the plugin pulls: that pull decides where a new project goes, and switching
profiles later does not move it. The preview shows a note for each rig whose
project is waiting.

Older Sync plugins still work. A plugin that does not support PSF Guard's
profile gets a new project under the profile it last reported with its
star-detection settings, else under the database's only profile. It does not
reuse a matching template, so Target Scheduler gets a copy. When PSF Guard knows
neither profile, the project stays under PSF Guard's profile, N.I.N.A. hides it,
and updating the plugin moves it on the next pull. The plugin and the server
tell each other what they support; see [data transfer](design/data-transfer.md#plugin-version-and-capabilities).

### Activate through a connected TS file

When an imported catalog keeps its TS source connected, activation uses
that connection saved on the database’s **Sync** page under
**Settings → Databases & rigs → Overview**. No separate Director
destination is needed. The activation preview shows the TS file and counts of
new and updated projects, targets, exposure templates, exposure plans and rule
weights. This transfer includes only the project being activated and its
referenced templates; other TS projects stay unchanged.

Existing TS descriptions, priorities, ROI, template settings and rule weights
remain unchanged. Director applies its planning fields and explicitly configured
scheduling limits. Collaboration requirements set a minimum altitude; a stricter
TS limit stays in effect unless you set a different scheduling limit in PSF Guard.
Closed projects stay closed. An inactive project stays inactive unless Director
is re-enabling a rig it previously turned off.

Click **Activate**. PSF Guard commits the owned catalog, then sends the reviewed
planning through the same guarded sync path as **Send planning**. TS keeps its
capture records, grades, and acquired and accepted counts. Turning off automatic
grade writeback does not disable an explicit activation.

If TS changed since the preview, activation refuses the stale preview. If TS
cannot receive the transfer after the local commit, the report shows
**Activated locally** and a short pending message. Expand **Error details**
to read the cause. The activation remains pending
until TS receives it. Use the send button for the pending TS delivery to
retry, or let the existing file-sync startup, change detection and schedule
settings retry approved deliveries, even when grade changes conflict. Each
approval guards the affected project and its referenced templates, so unrelated
projects can be delivered independently. Refreshing a staged Sync preview cannot
change or extend an activation approval. Retries use the frozen, reviewed planning;
later local edits are not sent. Click **Review TS delivery** to refresh the
preview before activating again. A conflicting TS edit or a transfer older
than 30 minutes requires this fresh approval. If TS was unavailable during
the preview, PSF Guard can activate locally, but a fresh preview must review TS
before any later delivery.

**Take Target Scheduler's values** reads the connected TS file into the saved
plan. The owned catalog changes when you activate that plan.

### Rigs at another site

A rig can run on another PSF Guard, at a remote observatory, with its own
database that N.I.N.A. and Target Scheduler write. To plan for it from here:

1. On that PSF Guard, open **Settings, Sync, Other PSF Guard servers** and
   click **Generate server pairing code**. Here, register it as a peer under
   **Settings, Remote PSF Guard** with its URL and the code, and pull its
   catalog into a database on this server. That copy is the rig
   here. PSF Guard adds it to planning and stores the rig's profile with it.
2. Open **Rigs, Setup** for the copy and set **Remote site** to the peer.
3. Activate as usual. Apply writes the rows into the copy, then sends the
   planning tables (projects, targets, exposure plans, templates and rule
   weights) to the peer through Sync's planning push, previewed and applied on
   the peer in one step. Captures and grades never travel this way.

The **Remote site** column of the report says what happened per rig: *Pushed
to* the peer, or the peer's refusal or the network error, in which case the
local activation still stands. The activation record keeps each remote rig's
push (`pushes`): the peer, whether it applied the rows, when it was last
tried and why it failed. Apply writes each one as waiting before it pushes,
so a push cut short still counts as not sent.

A remote rig whose site has not had the last activation (the site was
offline at Apply, the push failed, or it has not run yet) shows **Activation needed**
even when the local database matches the plan. The message reads "observatory-pi hasn't
received this activation" in the summary's tooltip and the bar, and
"Not sent to observatory-pi" on the rig's line under Rigs. The bar
and the activation dialog then offer **Send to observatory-pi again** (no
"again" before a first try); the dialog lists each such rig with the error
and when it was tried. Neither shows the button when no rig is remote or
every site has the activation. A push to a peer since removed from the
registry, or to one the rig no longer sends to, no longer counts: the rig's
warnings list a removed peer, and the plan stays on this server until Setup
picks another.

The server also sends it on its own once the site answers: a successful
**Test connection**, a sync with that peer other than a pull that writes, or
another push that reaches it. In the background it sends each rig database
that an activation still owes the peer, once per contact, and records how it
went. It sends only the latest activation of each plan, never one the site
already applied, and only from a server that may write rig databases. Every
planning push takes the server's Sync apply lock, so no two run at once, and
records its result under it; one running for a peer covers any contact that
arrives meanwhile. A pull that writes does not send: the site's rows may
have replaced the activated ones here, so the check may ask to activate
again first. The server log says what it sent and what failed.

The remote PSF Guard sees the pushed rows as ordinary Target Scheduler
projects with the same GUIDs, so its own Library and Sync work on them; it
does not become a second planner for them. The rig's Director plugin still
pulls its program from this server, the coordinator, and reports here.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/projects/{id}/activation` | `{ activation }`: the last applied activation (revision, framing and plan revisions, per rig the project, target and plan GUIDs, and `pushes`, each remote rig's `rig_id`, `peer_id`, `peer_name`, `applied`, `attempted_at_ms` and `error`, left out when empty) or `null`. A push to a peer no longer registered, or one the rig no longer sends to, is left out. |
| POST | `/projects/{id}/activation/preview` | Empty body. Computes and rolls back; returns the per-rig report and `preview_digest`. `422` until the project has a framing with a panel size and a plan with a ticked rig. |
| GET | `/projects/{id}/activation/check` | The preview's report, worked out on an in-memory copy of each rig database's planning tables; never writes and never takes a rig database's lock. |
| POST | `/projects/{id}/plan/take-target-scheduler` | `{ rig_id, plan_revision, framing_revision }`. Writes that rig's linked Target Scheduler project into the saved plan and framing drafts and answers the new revisions with `taken` and `left` lines; `409` when either draft was saved since, `422` when the rig has no database here or no project linked to the plan. |
| POST | `/projects/{id}/activation/apply` | `{ preview_digest }`. Commits each rig database in turn, records the activation, links new projects, then pushes each remote rig's planning rows to its peer; `409` when the digest no longer matches. Each rig row carries `push` (`peer_id`, `peer_name`, `applied`, `summary`, `error`) or `null`. |
| POST | `/projects/{id}/activation/push` | Empty body. Sends the last activation's rows again to each remote rig's peer that has not applied them (to every remote rig's peer when all have, or the record keeps no pushes), records the result, and returns one row per pushed rig; `422` before any activation. An unreachable peer is an `error` in its row, not a failed call. |

## Program pull

Early beta.

The Director plugin fetches its work from the coordinator the way Sync does:
over HTTP, on its own schedule, and it keeps running on the last program it
holds when the network is away.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/rigs/{rig}/program?coordinator_instance_id=&catalog_id=` | The rig's current program, built from the last activation: editing the plan does not change it until the next activation. Finished goals are left out and listed in `omitted`; past 256 goals the highest-priority ones are kept and the rest listed. Send `If-None-Match` with the last `ETag` to get `304` when nothing changed. `403` when the coordinator, catalog and rig do not match this server's binding; `422` until the rig has reported its equipment or an activated plan gives it work; `404` when the catalog is not registered here. |

The envelope carries the shared core's `Program` (schema 1): an `Assignment`
valid for 24 hours from the pull with one goal per activated exposure plan,
`requested` from the plan's `desired`, `accepted` from the rig database as it
stands, `attempts_remaining` at one and a half times the frames still owed,
and every goal eligible for the whole span so the plugin's own geometry adds
altitude, horizon and meridian windows from its constraints. `targets` come
from the panel rows, in ICRS milliarcseconds, with a position angle only when
the rig reported a rotator. A comet's target also has a `track`: points with
`at_ms`, `icrs_ra_mas` and `icrs_dec_mas` every 15 minutes across the
program, and its fixed position is the comet's position at the middle of the
program. Each point includes the panel offset relative to the moving nucleus.
A target the catalog marks as a comet that the minor-body catalog
cannot place is left out and listed in `omitted`. Programs without a comet
are unchanged; a plugin that predates tracks refuses a program with one. `recipes` bind each contribution's template to a
filter the plugin reported, by exact name or by bandpass, with gain, offset,
binning and readout mode checked against the reported controls. `links` join
each goal to its global project, objective, contribution, panel, Target
Scheduler project GUID, target GUID and exposure plan GUID. `rig` repeats the
profile's site, horizon, limits and rotation so the plugin can build
constraints, and `omitted` lists any plan row the program could not express
and why. The server binds the program through the core before answering; a
program that does not bind is a `422` with the reason, never a partial pull.

## Check-in and live status

Director check-in and acquisition reporting remain early beta. **Rigs ›
Live** also reads Sync reports for regular Target Scheduler monitoring.

| Method | Route | Body or query |
| --- | --- | --- |
| POST | `/rigs/{rig}/checkin` | `coordinator_instance_id`, `catalog_id`, `ledger_id`, optional `program_revision` (the revision the plugin runs), and `events`: up to 256 ledger `ExecutionEvent`s from that one ledger in ascending sequence, sent verbatim. Returns `acknowledged_through` (every sequence up to it is stored), `highest_seen`, per-event `outcomes` (`applied`, `duplicate`, `conflict`), the sequences in `conflicts`, and `program_revision` with `program_changed`. `400` for a page that mixes ledgers or rigs, runs backwards or is empty; `403` on a tuple mismatch. |
| POST | `/rigs/{rig}/operations` | Same envelope and acknowledgement as check-in, with up to 32 schema-1 preparation events. Independent contiguous cursor; gaps return `409`, changed duplicates report conflicts. Uses the paired client's existing `checkin:write` scope. Does not change capture credit or live status. |
| POST | `/rigs/{rig}/status` | `coordinator_instance_id`, `catalog_id`, `session_id`, `reported_at_ms`, optional `program_revision`, and `status`: the plugin's coalesced live report (phase, goal and target IDs, elapsed time, wait reason, safety, connectivity, queue depth), stored verbatim. `accepted: false` means a newer report was already held for that session, or a newer session exists. |
| GET | `/rigs/status` | Operator view, one row per bound rig (and any rig that reported and lost its binding): `catalog_slug` and `catalog_name`; `status` (or `null`) with `status_age_ms` and `status_stale`; capture `checkins` cursors; `contacts` (`program_pull`, `check_in`, `status`, each `{at_ms, detail}` or `null`, server receipt times); `connectivity` (`state` of `online`, `stale`, `offline` or `never`, `last_contact_ms`, `age_ms`); `assignments`; `pending_receipts`; up to 20 `recent_operations` (completed preparation events with their first server receipt time); and `sync` (or `null` when the database neither accepts Sync nor has heard from it): `last_contact_ms` and `plugin_version` of the newest Sync call, `latest_action` (the newest Sync audit entry other than a capabilities call, a flat-history poll or an unchanged star-detection snapshot: `at_ms`, `action`, `outcome`, `operation`, `detail`, `summary`), `problems` (for each kind of action whose newest attempt was refused or failed and with no later success of the same work, that entry, newest first), `sequence` (the newest [sequence report](design/data-transfer.md#sequence-status), or `null`) and `sequence_stale`. `active_projects` counts the database's projects in the Active state, or is `null` when the database could not be read. `GET /api/db/{id}/plugin-history?limit=` lists the database's recent notable Sync audit entries, newest first, up to 200 (default 50). A Sync call counts toward `connectivity`. |
| GET | `/rigs/summary` | What each rig is doing now, for the header's **Rigs** tab, the Sky and Night details. Each row has `rig`, `catalog_slug`, `catalog_name`, `status`, `status_age_ms`, `status_stale`, `connectivity` and `sync` as in `/rigs/status`, and three more fields, which `/rigs/status` also has. `report` is `director` or `sync`: the plugin whose report says what the rig is doing now, or `null` before either reports. `exposing` is true when a fresh report from either plugin says the rig is exposing, and `running` when one says a session or sequence is under way, including one that waits. The server answers from memory; it reads the planning store again only after that store changes, and opens a rig database only to read its catalog identity again. |

A receipt is stored once by ledger and sequence and never rewritten: a replay
is acknowledged again, a replay with different content is reported as a
conflict and left out, and a gap holds the acknowledged cursor back while the
later events are kept. Each acknowledgement covers one ledger and one contiguous
cursor, never a range across feeds. Saved captures the rig reported appear as
`pending` credit in the next program pull, capped at the frames still owed,
until grading turns them into `accepted` counts in the rig database. Check-in
and status both answer `program_changed` so the plugin knows to pull again;
neither of them alters a plan, a rig database or the program. Grades still
come from PSF Guard grading the images; a receipt is evidence that a frame
was taken, not that it passed.

Every program pull, check-in and status report is noted as contact with its
server receipt time, and the Live table derives connectivity from those alone.
For the status payload the Live table reads `phase` (or `state`),
`target_name` (or `target`), `operation` with monotonic `operation_elapsed_ms`
(falling back to `operation_started_ms`), `wait_reason`, `safety`, `queue_depth`
or `queue_state`, and `errors` (or `error`). `fresh_for_ms` declares the report's
lifetime, bounded to 15 seconds through ten minutes; older clients default to
ten minutes. Stale timers freeze at the reported duration. Completed operations
are shown separately, with completion and receipt ages: a reconnect is not a
new observation. Preparation history is metadata schema 22 and never affects
capture accounting. Nested native hooks are currently aggregate preparation
timings, not individual central receipts. The Sky
places a rig from `pointing`, `{ "ra_degrees": …, "dec_degrees": … }` in
ICRS (J2000) degrees with right ascension 0–360, when the plugin sends it:
the mount's position now, whatever it is doing. Without it the Sky uses the
center of the Target Scheduler target in the report, looked up by name
among that rig's own plan targets, and draws that place dotted and labeled
"at target", since it is a guess from the plan rather than a report. A rig
with neither is listed beside the map but not drawn. The phases `exposing`,
`imaging` and `capturing` count as exposing. The rest of the payload is
stored and shown nowhere yet.

A rig with only the PSF Guard Sync plugin has no Director report. Its
sequence report stands in: an `exposing` instruction counts as exposing
while the report is fresh, and the Sky places the rig at that
instruction's target. When both plugins report, a fresh exposing report
from either one is enough for the **Rigs** count. The **Rigs** tooltip,
the Sky and Night details show the Director plugin's report while it is
fresh and the Sync plugin's otherwise; **Live** shows both. The server
makes these choices and sends them in `/rigs/summary`.

The server keeps what these polls need in memory, so a poll rarely opens a
rig database:

- **Status and contacts:** the planning store's single writer keeps each
  rig's newest status report and plugin contacts in memory as it commits
  them, and loads them when the server starts.
- **The rig list:** names and database bindings are read from the planning
  store again only after another change to it.
- **Catalog identities:** each database's identity is read from its file
  again only when the registered databases change, PSF Guard adopts an
  identity, or a file could not be read last time.
- **The Live table's other columns:** assignments, check-ins, recent
  operations and weather are read again after a change to the store or a
  new weather report. Weather is also judged again each minute, since a
  report's freshness and the forecast hour depend on the time.
- **Active projects:** each count is kept for a minute, since N.I.N.A.
  changes project states too. A database that could not be read is tried
  again on the next poll.

## Visibility

Under the framing stage, **Visibility** times the target from each rig that
has a site in its rig profile, the way N.I.N.A.'s framing assistant does it
for one site. It is a strip there, sized to stay on screen with the sky: the
chart on the left, drawn at one unit per pixel so it fills its box and
nothing else, and beside it the rig, the verdict and the estimate, with the
legend and the nights table folded under **Legend and the next nights**.
The server spreads the rigs and their nights over its thread pool and
prepares each instant's Earth-side astrometry once for the Sun, the Moon
and the target, so a week for two rigs answers in well under a tenth of a
second. Tonight is the night under way: it runs from local noon to the next,
so in the afternoon it is the coming night and after midnight the one that
began the evening before. A verdict line says whether the target is visible
tonight and for how long: dark hours (Sun below −12°), hours the target sits
inside the limits Target Scheduler applies there, the peak altitude, the
Moon's phase, separation and hours up. Those limits are the higher of the
rig's and the plan's minimum altitude, the lower maximum, the rig's custom
horizon raised by the plan's offset once the plan's
[scheduling limits](#scheduling-limits) turn **Custom horizon** on, the
plan's meridian window, and the rig's meridian pause. A rig framed
separately is timed at its own center. Below it an altitude chart draws
the night from an hour before dusk to an hour after dawn: the target's track,
the horizon curve at the target's azimuth (or the flat minimum), the Moon's
track dashed, a marker at the target's meridian transit with the rig's
meridian pause drawn as a broken red stretch and left out of the visible
hours, and shaded bands for darkness and astronomical night. A table
gives the same numbers for the coming week, with each night's clear hours
and the marks or forecast that set them (see [Nights](#nights)). Pick
another rig from the list to compare sites.

### What moonlight costs

Under the altitude chart, a strip for each narrowband filter shows how much
longer to expose in tonight's moonlight, on the same time axis. At 2×, two
hours in moonlight match one hour with the Moon down. A brighter strip means a
longer exposure. Point at the strip for the value at that time, or open
**Moonlight by the hour** for a table. The strip covers only the time the rig
can image the target.

The values are predictions for a clear sky. They combine the Moon's position
and phase with measurements from the rig's own frames, because the same filter
can cost several times more at a dark site than under city light. They change
what a rig shoots only after you set a [moonlight limit](#limit-what-moonlight-costs),
and no frame is rejected because of them.

To measure a filter, PSF Guard needs:

- a [quality scan](SCREENING.md) of the rig's frames, which records each
  frame's background noise;
- a site location for the rig;
- at least 40 scanned frames with the same exposure, gain, offset and binning,
  not rejected;
- at least 20 of them in moonlight, including bright moonlight on three nights
  or more.

PSF Guard uses the filter's last 12 months, and looks back up to three years
when the last 12 months do not have enough moonlight. If a filter has dark
frames but too few in moonlight, its cost is **estimated** from another of the
rig's filters with the same gain, offset and binning. H-alpha, SII and OIII
can be estimated from each other. H-beta and dual-band filters are shown only
when measured. A filter without enough frames is listed as such, with no value.
No value is shown when the target is below 20° or within 10° of the Moon.

The Moon's brightness follows Krisciunas and Schaefer (1991).

### Limit what moonlight costs

A moonlight limit applies to rigs that Director schedules. Target Scheduler has
no such setting and ignores it.

**Update the Director plugin first.** A rig whose plugin does not support
moonlight limits starts no new work from a plan that has one, and shows a
message that asks you to update the plugin or remove the limits.

To set a limit for one rig:

1. Open the plan and find the rig's narrowband objective.
2. Select **Limit moonlight** under its template, and enter the limit. It starts
   at 3×.
3. Save and activate the plan.

To start new plans with a limit, set it on a library template instead: open
**Moon** for the template in **Settings → Presets → Exposure templates**.
Changing the library template does not change plans that already use it.

Director then skips the filter while its predicted cost is over the limit, and
returns to it when the cost falls. Moon avoidance still applies: both must allow
the exposure. A limited filter is also skipped while the Moon is up and within
10° of the target. While the target is below 20°, only Moon avoidance applies.

A limit also changes the order of work on that rig. Objective priority still
comes first. Among objectives of equal priority, Director shoots the filters
that moonlight costs most while the sky is dark, and the filters it costs least
while the Moon is bright.

The plan's nights to complete and the [Nights](#nights) tab then count only the
hours that the limit allows. When a plan still needs several filters, an hour
counts if at least one of them can be used.

Director uses the rig's own measurements, and repeats them once a day. A filter
with no value under **What moonlight costs** keeps only its Moon avoidance
rules. If the first measurement is not ready when the rig asks for its program,
the limit starts to apply at a later check-in.

### Estimates for a rig in the plan

A rig in the plan gets two estimates:

- **The hours it still owes**, its goal less the frames Target Scheduler
  already accepted there, and the nights that takes at the target's clear
  hours this week. Tonight counts from now; nights marked out or forecast
  cloudy count for less, and so do nights when every filter it still needs is
  over its [moonlight limit](#limit-what-moonlight-costs); nights past the
  week count as clear. This
  estimate leaves out the rig's other plans.
- **The rig's own schedule**, once the plan is activated there: the night
  the rig's runtime, Target Scheduler or Director, plans the last of the
  plan's frames over the next 14 nights. It ranks the plan against the
  rig's other work, as the rig itself will, and lists the other plans the
  rig shoots before then. A plan ranked behind others completes later than
  the hours alone suggest. It is the same schedule as on the
  [Nights](#nights) tab.
  - It counts only the plan's own exposure plans, as activated, not plans
    added to the Target Scheduler project by hand.
  - When the rig has every frame the plan needs, the panel says so.
  - When there is no projection, the panel explains why, for example:
    - the project is not active in the rig's database;
    - the database could not be read;
    - the rig has no site location;
    - the plan's project is in another N.I.N.A. profile.
  - When the rig's program leaves some of the plan's exposure plans out,
    the panel counts them and shows the rig's notes on why.

![Visibility for a plan activated on a rig: the estimate with a night marked out, and the night the rig's own schedule finishes the plan](images/visibility-projection.png)

| Method | Route | Body or query |
| --- | --- | --- |
| POST | `/projects/{id}/feasibility` | Optional `nights` (1 to 14, default 7), `center` (defaults to the saved framing's center; a rig framed on its own center is timed there), `rig_centers` (rig id to center: where the framing view has a separately framed rig now, saved or not; up to 64) and `start_ms` (default now; the first night is the one under way then). For every rig with a site: the `center` it was timed at, the applied `limits`, `nights` summaries, tonight's `curve` (five-minute samples of Sun, Moon and target altitude with the horizon at each azimuth), `availability` (each night's state, clear windows and marks, as on the night plans), `hours_needed` (the plan's goal less accepted frames) and `nights_to_complete` (at the target's hours up and available, marks and forecast counted, tonight's from `start_ms` on; nights past these count as clear; the rig's other plans are not counted); `warnings` lists rigs without a site. `400` for a `start_ms` outside 1970-01-02 to 2099-01-01; `422` until there is a center to time. |
| POST | `/rigs/{rig}/moonlight` | `position` (`ra_degrees`, `dec_degrees`) and optional `start_ms` (default now; the night under way then). For each narrowband filter in the rig's frames: `filter_name`, `exposure_seconds`, `frames` and `moonlit_frames` the measurement used, `basis` (`measured`, or `estimated` with the filter it is estimated `from`), `response` (moonlight's share of the dark background variance, or `null` when unknown) and `penalties`: one value every `step_ms` from `start_ms`, `null` in daylight or where there is no prediction. `422` for a rig without a location. |
| POST | `/projects/{id}/projection` | Optional `nights` (1 to 31, default 14), `start_ms` (plan from this instant; default now) and `runtime` (`auto`, the default, is each rig's own; or `target_scheduler` or `director`). One entry per rig the plan is activated on: `rig_id`, `catalog_name`, `runtime` and `outcome`. The `outcome` is `scheduled` (`completes_on`, the night the plan's last frame is planned or `null` when not within the nights, and `unscheduled`, its exposure plans that owe frames but the schedule leaves out), `done`, or `skipped` with a `reason`. For a scheduled rig, `dates`, `planned` (the plan's frames each night) and `others` (the rig's other plans scheduled while the plan owes frames, with their hours). Each entry's `notes` are the rig's night-plan warnings, and a push not yet applied. `warnings` lists rigs left out of the night plans. Writes nothing; a read-only account that may run calculations can call it. |

Times come from the shared core's planning-grade Sun and Moon positions and
the same horizon and limit rules the rig's geometry applies; they are
estimates for choosing targets and nights, not the rig's dispatch decision.

## Nights

**Rigs › Nights** shows every rig with a site across the coming nights:
rigs are rows and nights are columns. Choose the first
night with **From** and how many with **Nights** (7, 14 or 31); **Tonight**
returns to the night under way. A chosen date is the same night at every
rig. Without one, each rig starts with the night under way at its own
site, and the columns line up by date, so a rig far to the east can be a
night ahead of one in the west. The chips above the grid hide or show rigs.
On a phone the grid scrolls inside its own box.

Each cell is one rig's night, from dusk to dawn:

- the clear dark hours, and a bar from dusk to dawn with the clear part
  filled in;
- red for a night with no clear dark hours: marked not available, or
  clear only in daylight or twilight, as a cloud forecast can leave it;
- the night's mark: ✕ not available, ◐ limited, ✓ marked clear;
- a pin on a Director rig's night that has overrides;
- the Moon, lit percentage;
- a dot for each plan the rig would shoot that night, in that plan's color;
- the hours it would shoot, or **all done** once every plan has its frames.

The grid groups rigs whose sites lie within a degree of each other in
latitude and longitude, under the sites' names. Under each group, a row
shows bars for each night, from dusk to dawn like the cells' bars, with
their labels stacked beside them:

- **Cloud**: lighter shading means more cloud cover. A red edge marks hours
  over the site's threshold. A group without a forecast has no cloud bar.
- **Dew**: brighter shading means a smaller gap between air temperature and
  dew point. A red edge marks hours at or within the site's dew limit.
  Forecasts without dew point data have no dew bar.
- **Moon**: shows moonrise to moonset. Brighter shading means a higher or
  more fully lit Moon.

Hover the bars for cloud cover, the temperature–dew point gap, moonrise,
the Moon's highest point and moonset.

![Two rigs with Cloud, Dew and Moon bars below their night plans.](images/rigs-dew-grid-013.jpg)

The columns show November 4–10, 2026, from left to right. The drop on
November 9 marks a night shortened by the dew limit. Site coordinates are
outside the crop.

The server lists requested calculations as **Planning nights** in the
header’s job list, with a **Stop** control. Background jobs wait while the
calculation runs. The server saves the computed plans and
computes them again when a mark, an override, a forecast, a rig's setup or
a rig's database changes, and every two minutes for tonight, which is
planned from now. A rig reporting its status does not count as a change.
The plans read in the last ten minutes are kept current this way, as
automatic work (**Refreshing night plans**) that other work does not wait
for, so the page rarely waits. **Updated** beside **Nights** shows when the
plans shown were computed, and **Updating…** while newer ones are computed.
**Compute again** computes them afresh. An AI agent reads the same plans
with the MCP tool `get_night_plans` (see [MCP](MCP.md)).

A rig's work is what Target Scheduler would plan there: the active projects
of its database's N.I.N.A. profile (the one that owns most projects), with
each project's limits. Director plans reach a rig through the same rows.
Darkness in the cells is the Sun below −12°, as in [Visibility](#visibility).

### A night's plans and schedule

Choose a cell to open the night below the grid:

- **Dark**, **Clear**, **Moon** and **Load**: dusk and dawn, the clear
  hours, the Moon's phase and hours up in the dark, and whether the rig has
  work for the clear hours. **Load** shows the idle hours, or **Full** when the
  targets can use every clear hour. A Director rig counts only the plans
  activated on it.
- **The schedule** from the runtime that drives the rig: a timeline from an
  hour before dusk to an hour after dawn, with a block for each stretch on
  a target and its filter runs inside. Each filter run shows the closest
  the Moon comes to the target during the run; the angle is dimmed while
  the Moon stays below the horizon. Under the cloud band, a strip shades
  the Moon from its rise to its set, brightest where it stands highest and
  brighter the fuller it is. Its label gives the share of the Moon lit and
  the times it rises, stands highest and sets. Gaps are shaded by their
  reason: twilight, not available, Moon, meridian, below limits, all done,
  nothing fits, or, on a Director rig, held or left out by the night's
  overrides.
  Choose a block to see why that target was chosen, and for each of its
  filters the Moon's closest angle and highest altitude.
- **The plans this night**: only the targets the night applies to. The
  table lists first the targets the schedule above plans, in its order,
  with the frames planned. Then it lists the targets that are up and clear
  but not planned. Each row shows:
  - the usable hours: up, clear and allowed by Moon avoidance, with the
    hours Moon avoidance excludes;
  - the peak altitude;
  - the hours and frames left (**Left**);
  - for the rig's own schedule, the night its plan is done within the range.

  The other targets fold into **Not this night**, each with its reason:
  - its plan is done on an earlier night;
  - its filters' Moon avoidance excludes every clear hour;
  - it is above its limits only in hours that are not clear;
  - it is not above its limits inside its meridian window during darkness;
  - it is not above its horizon and altitude limits during darkness;
  - the sky does not get dark that night.

  Tonight's usable hours count the whole night, while its schedule plans
  only from now.

![A night's Target Scheduler schedule, with the scores behind the chosen block](images/nights-schedule.png)

![The plans this night, with the targets the night does not apply to folded below](images/nights-plans.png)

A rig whose database Target Scheduler runs gets a prediction of Target
Scheduler 5's own choices: its stickiness to a target for the project's
minimum time, twilight per exposure template, Moon avoidance, the meridian
window and the meridian flip zone, and its scoring rules with each
project's weights. A chosen block lists every target the planner looked at,
where each stood (chosen, lower score, not up yet, Moon avoidance and so
on) and each rule's part in its score. Target Scheduler still decides on
the rig: change a project's priority or whether it is active under
**Target Scheduler settings** (below), or its limits and rule weights in
Target Scheduler, to change the prediction.

The schedule is the rig's own runtime's, counted as a live run: it adds
time for slews, filter changes, dithers, autofocus runs and downloads, and
counts planned frames at each plan's acceptance rate so far. The night
plans API can also schedule a rig with the other runtime, or count as
Target Scheduler's own Scheduler Preview does; the page does not.

### Set how long a rig's steps take

Night forecasts allow time for each step of a rig's night. The night's
panel lists the times its forecast used, after the plans, with the scope
that set each one. When no scope sets a time, the forecast uses the
default:

| Step | Default | When the forecast adds it |
|---|---|---|
| **Download** | 15 s | After each exposure |
| **Dither** | 15 s | At each exposure template's dither interval, counted per filter |
| **Target change** | 90 s | When the rig changes target |
| **Filter change** | 10 s | When the rig changes filter |
| **Autofocus run** | 120 s | Before the night's first exposure, then at **Autofocus every** |
| **Autofocus every** | 0 (off) | Minutes between autofocus runs; 0 leaves autofocus out |

To set them for one rig, open the rig's **Setup**, open **Limits and
delivery**, fill in **Forecast timings**, and click **Save rig profile**.
To set them for every rig or for a site, open a plan's **Priority and
defaults** tab, pick the scope at the top, and fill in **Forecast timings
for every rig** or **Forecast timings for this site**. A rig's times
override its site's, and a site's override every rig's. Leave a field blank
to inherit. Over the API they are the `timing` key of
`PUT /preferences/{scope}/{id}` for the **global**, **site** or **rig**
scope; a project cannot set them.

A night's hours owed use the same times. Each exposure adds its download,
its share of a dither at its template's interval, and its share of
autofocus runs. Target changes and filter changes depend on the order of
work, so only the schedule adds them. The times affect forecasts only; the
plugin measures its own on the rig.

### Compare a night with its forecast

Once a night has begun, its panel shows **Planned and captured**:

- A table lists each target and filter: the frames and exposure time the
  night's forecast planned, the frames captured, and how many were
  accepted, rejected and not yet graded. A planned row with nothing
  captured is marked **missed**. A captured row the forecast did not plan
  shows **not planned**.
- **Time between exposures** gives the number of gaps from the end of one
  exposure to the start of the next, their total, median and longest.
  Gaps of 15 minutes or more are listed separately as breaks.
- A Director rig reports how long each preparation step took: centering,
  filter changes, dithers and the rest. The panel lists each step's count,
  total and median, and the part of the time between exposures that no
  reported step explains. A Target Scheduler rig reports no steps, so its
  time between exposures is not broken down.

The forecast is the last one PSF Guard computed before dusk that night.
PSF Guard saves one each time it plans a night that has not begun, as the
Nights page and the Live tab do. When nobody planned the night before it
began, the panel lists only what was captured. Frames are counted from the
rig's database by capture time, at the night's noon-to-noon span at the
site. A frame without a recorded start time or exposure length counts as
captured but is left out of the time between exposures.

Frames planned on one night count on the next, so the schedule shows when
each plan finishes. Nothing is planned in the past: the night under way is
planned from now, with the frames the rig has taken so far, so each time
the page refreshes it re-plans the rest of tonight. Tonight's panel puts
what the rig says it is doing beside its schedule, and a line marks now on
the timeline. The schedule plans by the site's local mean time, from
its longitude. It is an estimate of the order of work and roughly when it
happens, not a promise of clock times.

### Mark a night

With editor access, the night's panel ends with **Mark this night**:

1. Choose **Available**, **Not available**, or **Limited** with the hours
   that are clear. Leave **From** empty to start at dusk or **To** empty to
   end at dawn; times after midnight fall the next morning. The times are
   in the site's time zone when its **Time zone** is set under **Settings →
   Presets → Sites**, and in your browser's otherwise; the form names the
   zone.
2. Under **For**, choose **This rig only** for the rig (maintenance, a camera
   away) or **Every rig at** the rig's planning site for the sky (clouds).
3. Add a note if you like, such as "dome motor" or "high cirrus", and click
   **Save mark**.

Shift-click another night of the same rig to mark a run of nights at once.
**Clear mark** returns the chosen nights to the default, which is available.
A night's clear hours are where the site's mark and the rig's mark agree: a
rig marked down on a clear night is out, and a cloudy site keeps every rig
there out. Summaries and both schedules use the marks; a schedule waits out
time that is not clear.

Marks change night plans only. They never start, stop or block a rig, and
never reach a program, the plugin, Target Scheduler or N.I.N.A.: the rig's
safety monitor and N.I.N.A. still decide on the night.

### Who decides a rig's night

The night's title says who picks the rig's work: **Director decides** or
**Target Scheduler decides**, from the rig's **Mode** in [Rig
setup](#rig-profile), or PSF Guard's guess until one is set. Pairing a
Director plugin sets the mode to Director only when none is set. What the night offers to change
follows from it: a Director rig takes overrides for one night, and a
Target Scheduler rig has its Target Scheduler settings.

### Override a Director rig's night

On a rig Director drives, **Edit night** beside the schedule's heading
turns the timeline into the editor, and the night's overrides then narrow
the program the rig pulls for that night:

- Choose a block for its menu: **Pin it here** keeps only its target
  running over the block's stretch, **Leave it out from** the block's start
  to the end of the night, **Leave it out tonight**, move it 30 minutes
  later or earlier, or **Why this target**.
- Drag a block along the timeline, or select it and press the left or
  right arrow key to move it 15 minutes at a time: the move pins the
  block's target to its new time and leaves the target out of the stretch
  it moved from. A block moved again is measured from where it first
  stood, so its last move's pin and exclusion are replaced, and overrides
  made otherwise stay. A move onto another pin is refused.
- Pins and windowed exclusions are bands above the schedule. Drag a band to
  move it, drag an edge to change its times, or choose it to remove it. The
  bands and their edges take the left and right arrow keys too.
- Drag the hold line in from the right edge of the timeline to hold the
  rig from that time to the end of the night; drag it back past dawn to
  lift the hold. With the line selected, the arrow keys move it 15
  minutes, **Home** holds the whole night and **End** lifts the hold.
- Plans and targets left out all night, and the night's plan order, are
  chips above the timeline. **Set a plan order** orders the night's plans,
  in place of the rig's own order or observing preferences.

Under **Overrides**, **Add one by typing its times** enters a **Pin**,
**Leave out**, **Hold** or **Plan order** by its times instead. Tonight's
panel adds **Hold from now**, and **Next hour to** with a target, which
pins the next hour to it. A night marked not available offers **Hold the
rig all night**: a mark alone changes only the plans.

![A Director rig's night being edited: a block moved an hour later, a hold before dawn, and the unsaved changes above](images/nights-overrides.png)

The schedule shows each edit before it is saved, and the bar at the top of
the night lists what changed: **Save changes** keeps the edit and **Discard
changes** drops it. Saving an empty list returns the night to the rig's own
program. If someone else saved the night's overrides while the edit was
open, the save is refused and the night is read again. A pin whose subject
has no frames in its window is named as idle: the sky or the Moon rules it
out there. A session already running takes saved overrides at its next
check-in: it finishes the exposure under way, then follows the new program.

Overrides only take time away. In the program the rig pulls they narrow
each goal's windows, and a plan order sets the goals' priorities; the rig's
own geometry still applies its altitude, meridian and Moon limits on top.
An override never widens what a goal may do, extends an allocation or
relaxes a limit, and one that names a plan, target or exposure plan the
rig has no work for takes nothing. A night's overrides lapse when the
night ends, at noon. While a night ahead of the program's end has a plan
order, the program the rig pulls ends with the night under way, so the
next pull takes the next night's order or the rig's own.

A rig that stops counting as Director's pulls its program without its
overrides, and its nights can still be cleared. Saving refuses overrides
that would leave the rig a program it cannot take, as many pins on a large
mosaic can. Override times use the same time zone as marks; a zone the
browser does not know falls back to the browser's own.

### Change a Target Scheduler rig's settings

On a rig Target Scheduler runs, **Target Scheduler settings** under the
schedule is folded to a count of the active projects. Open it to list the
projects of the rig's N.I.N.A. profile, in any state, with their targets.
With editor access, **Change settings** lets each
project be set active or not and given a **Priority** (Low, Normal or
High), and each target be set active or not. The schedule above plans the
changes before they are saved, as Target Scheduler would read them, and
the bar at the top of the night lists them.

![A Target Scheduler rig's night with a project set inactive and another raised to high priority, planned before saving](images/nights-ts-settings.png)

**Save changes** writes the changed columns, and only those, of the rig's
N.I.N.A. profile to the rig's database. For a catalog kept in step with
Target Scheduler, they go to Target Scheduler's own file as well, and the
panel names it. These are Target Scheduler's own settings, so unlike a
Director override they last until changed back, for every night. Each row
is written only while it still holds what the panel read when **Change
settings** was clicked: if N.I.N.A. or another editor changed it since,
nothing is saved, the panel says which row, and the night is read again.

For a catalog kept in step, Target Scheduler's file finds each row by its
GUID, so a row without one is refused; fill the catalog's missing GUIDs
first. A row set differently in Target Scheduler's file than in the rig's
database is refused too. The automatic sync leaves planning settings as
they are, so bring the two into step in the database's **Sync** settings
under **Data Transfer**: **Merge databases** takes Target Scheduler's
settings, and **Send planning** sends the rig database's. The rig's
database is written first. If Target Scheduler's file then refuses the
write, the panel says so, and **Send planning** carries the change over.

Changing these settings needs a server that may write into rig databases
(database management). A rig that runs on another PSF Guard is changed
there, and a rig Director drives takes overrides instead.

### Weather telemetry and Director holds

**Availability:** 0.13 includes the server support described here. Weather
reporting and holds need a later Director plugin update. The published
0.1.0.3 Beta 1 does not include these controls. The plugin steps below apply
once that update is available.

Open **Rigs › Live** to compare each rig's **Observed** weather, from N.I.N.A.,
with its site's **Forecast**. Open the rig's **Weather** tab for temperatures, dew point,
humidity, wind and other supported values. Expand **Reported weather history
(24 hours)** to see earlier N.I.N.A. reports. Missing values stay blank; zero
cloud cover means the source reported zero.

Director uses its existing paired PSF Guard connection. In the plugin settings,
**Send NINA weather telemetry to PSF Guard** controls reporting. The selected
N.I.N.A. weather source must supply connected readings. Its source can be a
sensor or a weather service. The report time records when N.I.N.A. supplied
the values; N.I.N.A. does not expose the source's measurement time. PSF Guard
keeps one report per minute per rig/profile for 30 days and returns at most
1,440 reports per history request. Reports do not change image grades.

With a compatible plugin update, set up weather holds:

1. Open **Director Session > Session > Weather and roof**.
2. Choose **Hold and resume**.
3. Enable **Use PSF Guard site forecast**, **Use NINA reported cloud cover**,
   or both. Both are off by default.

The forecast uses the site's cloud threshold and optional dew limit from **Settings
› Presets › Sites**, including a paid source configured on the server. On a rig's
**Rig setup › Weather** tab, **Edit site weather** opens its planning site there. Provider
keys stay on the server; reading weather never requests a provider refresh.
N.I.N.A. cloud cover uses the same cloud threshold, independently of forecasts.

The forecast must match the rig's location. PSF Guard compares latitude and
longitude rounded to two decimals, as sent to the provider; elevation does not
change the forecast request. A rig without a location override uses its planning
site's coordinates. A mismatch or missing coordinates prevents the forecast
from clearing a hold. The Weather tab explains the problem. Select the rig's
current planning site and check its latitude and
longitude in the rig's **Site** tab.

Every enabled source must be fresh and clear. Missing cloud values, forecast
gaps, disconnections and stale reports hold the session. N.I.N.A. reports expire
after 90 seconds; each server decision expires within 30 seconds, including
request time. Cloud and forecast changes hold at the next exposure boundary:
the current frame can finish saving. Readmission uses the session's stable-safe
delay, weather budget and original night deadline. A change during final
dispatch validation can consume a reserved attempt without starting the camera;
Director never replays that attempt. The physical safety monitor and enclosure
interlocks still govern immediate interruption and safe shutdown.

The paired rig can `GET` and `POST /rigs/{rig}/weather`; a POST must match its
paired profile and acknowledges the exact sample ID. Operators can also read
`GET /rigs/{rig}/weather/history?from_ms=...&to_ms=...` (default: the last day).
Both reads return cached data only. Weather stays scoped to the rig and profile
and does not require an active acquisition.

<a id="cloud-forecasts"></a>

### Cloud and dew forecasts

Use a site's cloud and dew forecast to estimate when its rigs can image.
Forecasts are off until an editor turns them on for a site:

1. Open **Settings › Presets › Sites** and click **Edit** for the site.
2. Enter the site's latitude and longitude if they are empty.
3. Under **Weather forecast**, choose a provider in **Forecast**:
   - **Open-Meteo**: hourly, 16 days ahead; free for non-commercial use.
   - **MET Norway**: hourly, then every 6 hours, about 9 days ahead; free
     for any use.
4. In **Clear at or under**, enter the maximum cloud cover, in percent,
   that counts as clear. The default is 30%.
5. To exclude hours close to the dew point, set **No imaging within** to a
   whole number from 0 to 20 °C. For example, 2 °C excludes hours when air
   temperature is 2 °C or less above the dew point. Leave the field blank
   to ignore dew.
6. Click **Save site**. PSF Guard requests the first forecast at once.

![Weather forecast settings with a 30% cloud threshold and a 2 °C dew limit.](images/site-weather-forecast-013.jpg)

By default, **No imaging within** changes planning estimates only. With a
compatible plugin update, a Director Session can also use this limit for
optional [weather holds](#weather-telemetry-and-director-holds). It does not
replace the rig's safety monitor or enclosure interlocks.

PSF Guard sends the site's latitude and longitude, rounded to about 1 km,
to the provider when you save the site, every three hours, when you click
**Fetch now**, and when it retries after a failed request. It sends
nothing else, and nothing about a site whose forecast is off. If a site has
a dew limit but its stored forecast lacks dew points, the server requests
an update after 30 minutes, subject to the provider’s retry time.

- **Fetch now** requests a new forecast at once. Within 2 minutes after a
  forecast arrives, within a minute after a failed request, or before the
  provider's own `Expires` or `Retry-After` time, it sends nothing, and the
  panel shows when to try again.
- After a failed request, the panel shows the error. PSF Guard tries again
  after 15 minutes, then waits longer after each further failure, up to 6
  hours. A failed **Fetch now** does not lengthen that wait.
- MET Norway can reply that nothing has changed. The panel then shows when
  MET Norway confirmed the forecast unchanged, and night plans use it for
  12 more hours.
- A new elevation, threshold or dew limit keeps the forecast. A new provider, or a
  move of the site by about a kilometre or more, discards it and requests
  a new one.

In night plans, a forecast works like a mark for every rig at the site:

- An hour counts as clear when cloud cover is at or below the threshold.
  With a dew limit, the air temperature must also be more than that limit
  above the dew point. If either temperature or dew point is missing, only
  cloud cover counts. A night with clear conditions throughout its dark
  hours is available. A night with no clear hours when the Sun is below
  −6° is not available. Other nights are limited to their clear hours,
  which may include twilight.
- A mark set for the site overrides the forecast for that night. A rig's
  own mark still applies with the forecast.
- A forecast is used for 12 hours after it arrives. Hours after the
  forecast's last hour, nights the forecast does not reach, and every night
  once the forecast expires count as clear. Hours before its first hour
  have passed, and count as not clear.
- The **Nights** grid uses a cloud icon when cloud cover removes dark hours
  from a night plan, and a drop when the dew limit removes hours that pass
  the cloud threshold. Both icons appear when both limits remove hours.
  A cloud icon also identifies a forecast that leaves all dark hours clear.
  The cell's label explains the cause of any excluded hours. The grid
  credits each provider below the bars.
- The selected night's panel shows the forecast's provider, receipt time,
  allowed hours and any cloud or dew limit. Its timeline shows hourly cloud
  cover and, when available, a dew band. Brighter dew shading means a
  smaller gap between air temperature and dew point. A red edge marks
  hours that exceed the cloud threshold or fall at or within the dew limit;
  the legend lists these hours. Hover a dew hour for temperature, dew point
  and humidity.
- By default, a forecast changes night plans. With a compatible plugin update,
  a Director Session can also use it for optional [weather holds between exposures](#weather-telemetry-and-director-holds).
  Forecasts never replace the observatory's safety monitor or close a roof.

![November 9 night schedule with a dew limit from 4 AM to 7 AM.](images/night-dew-schedule-013.jpg)

The 2 °C dew limit ends this night's clear hours at 4 AM. Cloud cover stays
within the 30% threshold throughout the night.

To use a paid Open-Meteo plan, your own Open-Meteo instance, or to add contact
details to each request, set `[server.forecasts]` in the
server's configuration file; see the [README](../README.md).

### Rig cards on the Live tab

**Rigs › Live** shows each rig as a card. Click **Table** to see the rigs
as rows instead; the URL stores the choice (`liveView=table`). The table
also lists each rig's completed operations and its plugin history.

The running rigs come first, on larger cards. The others follow on smaller
cards under **Not running**. A rig is running while a fresh report from the
Director or Sync plugin says a session or sequence is under way, even when
it waits for darkness or safe weather. **Offline** is gray, because a rig
that is switched off is not a problem; **Quiet**, for a rig last heard from
3 to 30 minutes ago, is yellow.

Each card shows:

- the rig's connection, the number of problems, and what the Director or
  Sync plugin reports it doing;
- the newest light in the rig's database. Click the preview to open the
  light in **Images**. The caption shows when the server received the file,
  for a light a plugin uploaded, or when it was captured otherwise;
- the newest light's guiding RMS, camera temperature, star count and HFR,
  its altitude at capture (from its airmass) and pier side, as N.I.N.A.
  recorded them, the mount's pointing from a fresh Director report, and
  the last meridian flip from the Sync plugin's report. A value the rig
  does not report is left out;
- HFR and guiding RMS over the frames of the newest light's night: every
  frame in the 16 hours before it, back to the first gap of six hours or
  more. The lines are scaled separately, so compare each line's shape, not
  their heights;
- the rig's problems, tonight's clear hours and plans, and its weather.

A card reads its newest light every 30 seconds, so a new light appears
within a minute of the server receiving it. **Refresh live status** reads
it at once. `GET /api/db/{id}/images/newest` returns the newest light
(`newest`, or `null` for a database with no lights) and the night's frames
(`night`, oldest first, at most 500).

### Check that changes reach each rig

A Target Scheduler rig gets the server's plan changes only when its Sync
plugin pulls planning, and a Director rig only when its Director plugin
pulls its program. **Rigs › Live** lists a problem on the rig's card, and in
the table's **Plugins** column, when:

- the Sync plugin sent captures in the last three days but pulled no
  planning in that time. Click **Pull planning** in the Sync plugin, or add
  the Pull PSF Guard Planning instruction to the N.I.N.A. sequence;
- a Director rig called in during the last day, but its plugin pulled no
  program for six hours before that call. The problem identifies which
  plugin still calls. When only the Sync plugin calls, Target Scheduler
  picks the targets;
- a plugin is paired more than once under one name. Each pairing shows when
  it was made and, for the Sync plugin, its last call and version. Click
  **Open Rig setup** and remove the pairings the plugin no longer uses on
  the **Plugins** tab;
- the database accepts the Sync plugin, but neither plugin is paired.

A rig whose real database is on a Sync peer gets planning by push, so it is
not checked for pulls. When an activation or rig scheduling changed the rig's
planning after the Sync plugin's newest pull, the table shows that N.I.N.A.
gets the changes at the next **Pull planning**. Click **History** to see
when the Sync plugin last pulled planning and grades, when it last sent
captures, and when rig scheduling last changed the rig's projects.

The MCP server's `get_live` and `list_rigs` return these as each rig's
`reach`, and `get_rig_scheduling` returns `last_applied_ms` and
`planning_pulled_ms`. `remove_pairing` removes one pairing.

### Tonight on the Live tab

Each rig's card and the table's **Tonight** column show the rig's clear
hours tonight and the plans it would shoot. The link opens tonight's
schedule on the **Nights** tab.

| Method | Route | Body or query |
| --- | --- | --- |
| POST | `/night-plans` | Optional `rigs` (ids; none is every rig with a site), `first_night` (`YYYY-MM-DD`: the same first night at every rig), `start_ms` (without `first_night`, each rig's first night is the one under way there at this instant; default now), `nights` (1 to 31, default 7), `schedule_nights` (how many nights from the first to schedule, default 0), `explain` (a scheduled night, `YYYY-MM-DD`, whose blocks list every candidate and its scores), `runtime` (`auto`, `target_scheduler` or `director`; `auto` is the rig's own), `fidelity` (`estimate` or `target_scheduler_preview`), `utc_offset_minutes` (the clock the Target Scheduler emulation plans by; default local mean time), `plan_from_ms` (schedules plan nothing before it; default now) and `override_draft` (`rig`, `date` and `entries`: an unsaved list of one Director rig's overrides for one planned night, planned in place of the stored list; `409` for a Target Scheduler rig, `422` for entries the night refuses) and `ts_draft` (`rig` and `changes`, as `PUT /rigs/{rig}/target-scheduler` takes them without `was`: planned in place of what the rig's database holds). Per rig: the runtime, the plans it owes with their limits, `nights` (darkness, clear hours, marks, Moon, each target's hours, the load and `override_count`), `schedule` (blocks, gaps, frames per plan and the night each completes, the assumptions, each night's `overrides` and, for Director, `goals` with the GUIDs overrides name), `time_zone` (the planning site's), `ts_projects` (every project of the planned profile with its targets, as saved), `ts_save` (the files saving Target Scheduler changes writes, or why it cannot), `mark_revisions` and `warnings`. Also `computed_at_ms` and `refreshing`: the server keeps the plans of a request without `start_ms`, `plan_from_ms` or a draft, answers it from them while what they were computed from is unchanged, and computes them again when it changed. A kept view of the night under way ages after two minutes, and so does a view when its first night begins or a forecast it used expires; an aged one is answered at once with `refreshing` set while a newer one is computed, unless it is more than ten minutes old or its first night has ended, when the request waits. `refresh: true` computes them afresh. The jobs route lists each computation, a person's work or the server's own refresh, and `POST /api/previews/night_plans/{key}/stop` stops it: everyone waiting for a kept view then gets the view kept, and a request with an edit gets `409`. Writes nothing to the rigs' databases. A kept computation planned by each rig's own runtime saves the rig's forecast for each scheduled night that has not reached dusk, which `GET /rigs/{rig}/night-review/{date}` reads. A read-only account that may run calculations can call it. |
| GET | `/night-availability` | `scope` (`site` or `rig`), `id`, `from` and `to` (`YYYY-MM-DD`). The scope's marks and the `revision` to send back with a change. |
| PUT | `/night-availability/{scope}/{id}` | `expected_revision` and `marks`: up to 62 nights, each a `date`, a `state` (`available`, `unavailable` or `limited`), `windows` (for `limited`: UTC instants inside that night's noon-to-noon span) and an optional `note`. Replaces those nights' marks in one transaction. `409` on a stale revision; `422` for hours outside the night or a scope with no location. |
| DELETE | `/night-availability/{scope}/{id}` | `expected_revision` and `dates`: returns those nights to the default. |
| GET | `/rigs/{rig}/night-overrides` | `from` and `to` (`YYYY-MM-DD`). The rig's `runtime` and each night in the range with overrides. |
| GET | `/rigs/{rig}/night-overrides/{date}` | One night's `entries`, its `revision` (0 while it has none) and the rig's `runtime`. |
| GET | `/rigs/{rig}/night-review/{date}` | A night that has begun at the rig's site: `forecast`, the forecast saved before it began (its `saved_at_ms`, `runtime`, `timing` and planned `rows` by target and filter), or `null`; `rows`, one for each target and filter planned or captured, with `planned_frames`, `planned_seconds`, `captured`, `accepted`, `rejected`, `pending` and `captured_seconds`; `totals`; `between` (`count`, `total_seconds`, `median_seconds` and `longest_seconds` of the gaps under 15 minutes from one exposure's end to the next one's start, `unexplained_seconds`, the part no reported step explains or `null` without reports, and `frames_without_start`); `steps`, each kind of preparation step a Director rig reported (`step`, `count`, `total_seconds`, `median_seconds`), or `null` for a rig Director does not run; `pauses`, gaps of 15 minutes or more; `span`, `runtime` and `warnings`. Frames are read from the rig's database by capture time within the night's noon-to-noon `span`, of the rig's planned profile when it can be told; `422` for a rig with no location or a night with more than 20,000 frames. Reads the rig's database and writes nothing. |
| PUT | `/rigs/{rig}/night-overrides/{date}` | `expected_revision` and `entries`, up to 32: `{"kind":"pin","subject":…,"window":{…}}`, `{"kind":"exclude","subject":…,"window":{…}}` (no `window` for the whole night), `{"kind":"hold","from_ms":…}` (no `from_ms` for the whole night) and `{"kind":"order","plans":[…]}`. A `subject` is `{"kind":"plan","plan_id":…}`, `{"kind":"target","target_guid":…}` or `{"kind":"exposure_plan","exposureplan_guid":…}`. Replaces the night's list; an empty list clears it. `409` on a stale revision, or for a non-empty list on a rig Target Scheduler runs; `422` for windows outside the night's noon-to-noon span, overlapping pins, a second order or hold, a night that has ended, a rig with no location, or a list that would leave the rig a program that does not validate. Editors only. |
| DELETE | `/rigs/{rig}/night-overrides/{date}` | `expected_revision`: returns the night to the rig's own program, on any rig. Editors only. |
| PUT | `/rigs/{rig}/target-scheduler` | `projects` (each `project_id`, an optional `priority` of `low`, `normal` or `high`, an optional `state` of `draft`, `active`, `inactive` or `closed`, and `was`: the `priority` and `state` as read) and `targets` (each `target_id`, `active` and `was_active`). Writes the changed columns to the rig's database and, for a catalog kept in step with Target Scheduler, to Target Scheduler's file, all or nothing. `409` when a row no longer holds what was read, for a rig Director drives, or for a rig on another PSF Guard; `422` for a row without its `was` values. Editors only. |
| GET | `/sites/{site}/forecast` | The site's forecast `settings` (`provider`: `open_meteo` or `met_norway`, `cloud_threshold_percent` and `dew_limit_celsius` when set), the provider's `attribution`, the stored `forecast` (each hour's total, low, mid and high cloud cover, and `temperature_celsius`, `dew_point_celsius` and `humidity_percent` at 2 m, each left out when the provider gives none), whether night plans use it now (`fresh`), the last request's `status` (time, error and failures in a row) and `next_refresh_ms`. |
| POST | `/sites/{site}/forecast/refresh` | Requests the site's forecast now and returns the same view; a failed request returns the view with the error in `status`. `422` when forecasts are off, the site has no location, another refresh is running, within 2 minutes of the last forecast or a minute of a failed request, or before the provider's `Expires` or `Retry-After` time; the error says how long to wait. Editors only. |

## Framing drafts

A global project can carry one framing draft: the target center, the camera
angle, the mosaic's panels, which rig's field defines a panel, which other rigs to
overlay, and the survey and zoom the operator was looking at. Drafts are
editable and versioned; activation later freezes intent from them. The shared
core computes every footprint, so the browser only draws.

| Method | Route | Body or query |
| --- | --- | --- |
| POST | `/framing/preview` | Stateless. `center`, `position_angle_degrees`, `panel` (`width_degrees`, `height_degrees`), `layout` (`min_overlap_percent` and `panels`, each `id`, `x`, `y` and `locked`) or, as older clients send it, `mosaic` (`rows`, `columns`, `overlap_percent`), optional `overlays` (other fields to place on the center) and `view` (`center`, `rotation_degrees`). Returns each panel's sky corners, its `row` and `column` and whether it is `locked`, with a view its corners as offsets from the view center with the view's up as `+eta`, and `issues`: each thin overlap, gap, lone panel or set of disconnected groups with the panels and the `percent`. `400` for no panels or more than 256, two panels with one id or on one spot, a panel `name` or a `name_pattern` that is not valid, two panels called the same, an extent past 30 degrees, a grid above 16 by 16, or a view that cannot see the center. |
| GET | `/projects/{id}/framing` | The project and its draft, or `draft: null`. |
| PUT | `/projects/{id}/framing` | The whole draft with `revision` set to the one read (0 when none existed); a body with `mosaic` in place of `layout` (and in a rig framing) is read as that grid. A panel may carry `angle_offset_degrees` (its turn from the framing's angle, −180 to 180; absent is 0), a `name` (see [Name mosaic panels](#name-mosaic-panels); absent, its id is its name) and, when locked, `measured` (its shot geometry, as `GET /projects/{id}/mosaic` reads it) and `plan_at_shot_angle` (`true`: activation sets the panel's target's angle to the angle its frames were shot at; dropped from a panel that is unlocked or not measured from its frames). `409` when it moved; `400` when `project_id` disagrees with the URL, the geometry fails the core's checks, or `view_fov_degrees` is outside 0.02 to 180; `404` for an unknown project or `panel_rig_id`; `422` with the panels' names when it moves or turns a panel locked in both the stored draft and the body, or moves the center, angle or panel size under a planned one: a shared center or angle a rig's own framing follows counts, and so does a panel size given or taken away. A locked panel's `measured` in the body is not taken: the server writes its own reading of the panel's frames (the stored geometry when they cannot be read now), and an unlocked panel carries none. `layout_revision` moves only when what activation writes changes; centers and angles within 1e-7° of the saved ones count as unchanged, and locks, the minimum overlap and a layout's `name_pattern` (how the planner names panels added later) are not part of it; turns, panel names and `plan_at_shot_angle` are, and so is shot geometry that moves a panel by more than half an arcminute, 0.05° of angle or a thousandth of a side, or that appears or goes more than a quarter of the panel's shorter side from where the panel is planned. A new frame count, a night's new solves, or the reading written when a panel is locked where it was shot are not. |
| GET | `/rigs/profiles` | Every registered database bound to a rig: `rig`, `catalog_slug`, `catalog_name`, the rig `profile` (or `null`) and its `field_of_view`. Unbound or unreadable databases are left out. |

Offsets are gnomonic (tangent-plane) degrees with east positive, exact for any
field a camera sees. A panel's `x` and `y` are panel widths toward the
camera's right (west at angle zero) and heights toward its up. Panel rows
count from the top of the mosaic as the camera sees it and columns from the
east. Meta store schema 29 rewrote every saved grid as the panels it makes,
in place and under the same revisions. Typed models:
[framing](../crates/director/core/src/framing.rs),
[layout](../crates/director/core/src/framing/layout.rs) and
[draft](../crates/director/meta/src/framing.rs).

## Offline sky maps

N.I.N.A. publishes its framing assistant's whole-sky caches for download:
the DSS plates (3.3 GB), and the Northern Sky Narrowband Survey in SHO
color with stars (1.4 GB) and starless (0.5 GB). Each is a folder of 5°
tiles with a `CacheInfo.xml` index, the same format N.I.N.A. keeps under
`%LOCALAPPDATA%\NINA\FramingAssistantCache`. PSF Guard reads such folders
from its offline sky maps folder and offers each as a survey layer, called
`nina:<folder>`, rendered on the server from the tiles that cover the view
(the 75, 150 or 500 px versions for wide views, the full tiles when zoomed
in) and cached like a fetched cutout. Nothing leaves the machine.

### Install a map

Open **Settings › Storage & backups › Offline sky maps**. The page lists
the three sets with their download size and license, and shows which are
installed.

1. Click **Install** beside a set. PSF Guard downloads it from
   nighttime-imaging.eu; nothing is downloaded before that click.
2. The page shows the download's progress, and the job list has a row for
   it. **Stop install** ends it and leaves nothing partly installed.
3. PSF Guard checks the file against the size and SHA-256 recorded for that
   set, unpacks it beside the maps, and puts it in place whole. Framing
   offers the new layer at once.

An install needs free space of about twice the download while it runs: the
download and its unpacked files sit side by side until the download is
removed. The page warns when the folder's volume has less. If N.I.N.A.
replaces a file, the check fails and the page explains that a PSF Guard
update is needed; the installed map, if any, is left as it is.

**Install again** replaces an installed set only once the new copy is
whole. **Remove** deletes a map's files from the server, after you confirm.
Removing a map and choosing the folder need database management.

The first time Framing opens with no offline map installed, it offers the
whole-sky set under the stage: **Install**, **Not now** or **Other maps**,
which opens the Settings page. **Not now** is remembered in that browser.

### Where maps are kept

Maps have a folder of their own, `sky-maps` in PSF Guard's data folder
(`/data/share/psf-guard/sky-maps` in the Docker image), so clearing or
moving the cache does not touch them. **Offline sky maps folder** on the
Settings page chooses another folder; `PSF_GUARD_SKY_MAPS_DIR` sets the
default for a server started from the command line. After a change, maps
already installed stay in the old folder: copy their folders into the new
one, or install them again.

Earlier versions installed maps under `<cache>/director/sky-maps/`. Maps
found there still work. The page marks each one, and **Move** puts it in
the offline sky maps folder.

### From the command line

```bash
psf-guard sky-maps install full
psf-guard sky-maps install nsns-ohs --dir /path/to/sky-maps
psf-guard sky-maps list
```

`install` does what the Settings page does, into the default folder or
`--dir`; give `--dir` the folder chosen in Settings when one is set there.
It also takes a zip URL, which has no recorded size or hash to check
against. A folder copied from a rig's own framing cache works as well: put
it in the offline sky maps folder. A running server offers a new folder
within half a minute. The maps carry their own licenses (the NSNS sets are
CC BY-NC-SA); the attribution line under the framing view shows it.

### How Framing uses a map

An offline map is preferred wherever it can stand in for an online survey:
the DSS set for the DSS2 color plates and the SHO set with stars for the
online NSNS SHO layer (`stands_in_for` on the survey listing gives the
pair). A plan whose framing was saved on the online layer opens on the
offline map; the online layer stays a click away on its chip, and a layer
picked by hand is kept in this browser and comes first.
When the server first lists a set it decodes the smallest version of every
tile into memory in the background, a few tens of megabytes, so the first
wide view renders at once; and once a framing view has its own tile, the
browser quietly fetches wider views of the same place out to a hemisphere,
which the server keeps, so zooming out and the next visit have a picture
already. A view's own tile is asked for a little wider than the view (three
tenths more) at the stage's own pixel density, up to the server's 2048
pixels a side, so the picture is sharp across the whole stage and not only
where the last narrow tile happened to land.

## Sky survey cutouts

The framing view draws on survey imagery fetched by the server from the CDS
HiPS2FITS service, the same source N.I.N.A.'s framing assistant uses. The
survey list matches N.I.N.A.'s: DSS2 color, red, blue and near infrared, SDSS,
DESI Legacy, SkyMapper, 2MASS, CTA-FRAM, the Mellinger panorama, the Finkbeiner
H-alpha composite and the Northern Sky Narrowband Survey layers. Narrowband
layers are marked as such and never stand in for one another.

| Method | Route | Body or query |
| --- | --- | --- |
| GET | `/sky/surveys` | The allowed surveys: `id`, `name`, `hips`, `kind` (`broadband`, `narrowband`, `panorama`), `bandpass`, `attribution`. |
| GET | `/sky/search` | `q` (2 to 64 characters typed so far), optional `limit` (8 by default, at most 25) and `online` (false by default). Answers `local`: the Seiza object catalog's names starting with `q`, one row per object with `name`, `common_name`, `kind`, ICRS degrees, the `matched` designation or alias and `source`, an exact match first, plus whether the catalog is `available`. With `online=true` it also asks CDS Sesame through the cache: `online` (the resolved name or null), `online_state` (`hit`, `miss`, `failed`, or `skipped` when not asked), `online_note` and `online_cached`. |
| GET | `/sky/resolve` | `name`: an object name. The local Seiza catalog answers a name it knows in full (source `Seiza object catalog`); otherwise CDS Sesame (Simbad, NED, VizieR), whose answers are cached under `director/sesame` in the cache root, hits for ninety days and misses for a day. Returns the resolved `name`, ICRS `ra_degrees` and `dec_degrees` and the `source`; `404` when no catalog knows the name. A catalog position, not a pointing solution. |
| GET | `/sky/objects` | `ra` and `dec` in ICRS degrees, `fov` (stage width in degrees), optional `aspect` (width over height, 4:3 by default), `at` (Unix milliseconds, now by default), `limit` (300 by default, at most 1000), `limit_mag` (16 by default), `catalogs` (comma-separated catalog prefixes to keep in `objects`, matched against the letters a designation starts with; every catalog when absent) and `hide` (prefixes to leave out; `PGC,HD` when neither is given, nothing when `catalogs` is, empty to hide nothing). Answers the marks within the stage's reach: `catalogs` and `hidden` (the prefixes applied), `objects` from the Seiza object catalog by prominence after the catalog filter, `minor_bodies` (comets and asteroids from its minor-body catalog at `at`, brightest first, with motion and a tail or motion direction), and `solar_system` (Sun, Moon and planets from the built-in ephemeris). Each catalog layer says whether it is `available` on the server and, if not, why. |
| POST | `/sky/visible-region` | The sky a rig has in view, in the dark, for at least a minimum time without a break, counted over a set of nights: what Framing's **Sky in view** overlay draws. Body: `rig` (the rig's id); optional `minimum_minutes` (0 to 1440; the rig's Target Scheduler minimum time when absent); optional `span`, `now` for 31 nights in a row or `year` for every night of a year, of which 53 are measured, one every 7, and the rest worked out from them; optional `priority`, `interactive` for a picture a person asked for by a click (it runs as a person's work does: on the interactive share of the cores, and background work waits for it) or `viewed`, the default, for one a page draws on its own (it waits for a person's work to end, then runs on the background share, and nothing waits for it); optional `measured`, `true` with `span: year` to have each measured night's grid sent too (`400` with another span); optional `first_night` (`YYYY-MM-DD` from 1970-01-02 to 2098-12-31, the evening's date at the rig's site). Without `first_night` the nights start from the night under way at the rig's site, or from the next one once its dark has ended (a night that never gets dark ends at 06:00 local mean time), so a request in the morning counts the nights to come; and, without `span` or with `now`, optional `nights` (1 to 31 in a row; 1 without `span`). In view means the Sun below −12° and the place above the horizon resolved for the rig (its own, else its site's custom horizon, with the horizon offset; whether or not a plan turns Custom horizon on) and inside the rig's altitude limits, on the five-minute samples feasibility and night plans use. A run shorter than one sample never counts. Answers `nights`, the nights measured (each `date` with `dusk_ms` and `dawn_ms`, `null` when it never gets dark), `span`, `every_nights` (1, or 7 for a year) and `nights_counted` (the length of `nights`, or 365 for a year: every night from the first measured to the last); `grid` (`degrees` 2, `columns` 180 of right ascension from 0h, `rows` 91 of declination from the south pole) and `counts`, base64 of two bytes for each grid node, low byte first, row by row: on how many of the nights counted the node meets the minimum; for a year asked for with `measured`, `measured`: `in_view`, base64 of each measured night's grid in turn as a bit a node (the lowest bit of each byte first, `bytes_a_night` bytes a night, 2048), and `turn_degrees_a_night` (1), the turn in right ascension the nights between are worked out with, so a client can add up any run of the year's nights itself (the grids are read from what the year kept, so asking for them measures nothing again; a year's answer is about 54 kB without them and 199 kB with them); `every_night` (left out for a year, whose picture leaves clear the sky in `at_least` instead): `lines`, closed lines of `[ra_degrees, dec_degrees]` in ICRS around the sky that meets the minimum on every night, each running with that sky on its left seen with north up and right ascension rising to the right, `sky_fraction`, its share of the whole sky, and `declinations`, the southernmost and northernmost declination inside the lines or `null` when no sky is; `at_least`, for a year only, the same for sky that meets it on at least `nights` nights of the year in total (`nights` is 7; this is the sky Framing leaves clear in Year); `any_night`, the same for sky that meets it on at least one night, or `null` for a single night; `site`, `planning_site`, `location_from` and `horizon_from` (`rig`, `site` or `none`); `horizon` (`custom` or `flat`); the applied `limits`; `minimum_minutes` and `rig_minimum_minutes`. Lines are placed to about an eighth of a degree on the 2° grid. For a year, a night between two measured nights counts a place only when both measured nights have it in view, each turned in right ascension to that night in steps of 2°; the every-night line is then within about 2° of the line from measuring all 365 nights, and the counts err low. `404` for an unknown rig; `400` with the reason for `nights` or `minimum_minutes` out of range, `nights` sent with `span: year`, a `first_night` that is not such a date, or nights that end after 2098-12-31; `422` when the rig has no location (choose a Planning site in Rig setup) or its altitude limits leave nothing to image. Each night's grid is kept in memory by site, horizon, limits, night and minimum time (in whole samples). A year's grids and night skies are kept apart from the month's, which Nights shares, so a look at the year lets go of none of them; each reads a night the other already holds, so the five nights a year shares with the month are measured once. The request answers when the picture is ready and has no row in the job line. It measures in a pool of workers leased from the interactive budget and holds the interactive guard; requests for one span measure one at a time, so a second request for the same nights waits and reads the kept grids; `now` and `year` wait in separate turns, so a year being measured does not hold up the month, and each runs on its own lease. A request whose caller hangs up or cancels starts no more work. Not yet kept, `now` takes about 0.2 s with 8 workers (a 16-thread machine), 0.5 s with 2 and 0.9 s with 1; `year` takes 0.4 s, 1.0 s and 1.9 s. Kept, both take under 0.1 s. |
| POST | `/sky/visible-places` | On how many of the nights some places are in view, each place measured itself by the rule `/sky/visible-region` measures a grid node with: what Framing's **Sky in view** group states for the target and the middle of the stage. Body: `rig`, `minimum_minutes`, `span`, `first_night`, `nights` and `priority` as for `/sky/visible-region`, and `places`, 1 to 16 positions with `ra_degrees` (0 up to 360) and `dec_degrees` (−90 to 90) in ICRS. Send the picture's first night as `first_night` to count the same nights. Answers `first_night`, `nights_counted` (365 for a year) and `places`, each with its position and `nights_in_view`; for a year also `at_least_nights` (7) and, on each place, `at_least`: whether its count reaches that, so whether it is inside the year's solid line. For a year the place is measured on the 53 measured nights, where it is and at up to three steps of 2° of right ascension either way, and the nights between are worked out as the picture works them out, so a place on a grid node gets that node's count. A place in view on every night is inside the every-night line, one in view on some between the lines, one in view on none outside both. Errors as for `/sky/visible-region`, and `400` for `places` out of range. With the nights' skies kept it measures no grid and takes about 0.01 s; it waits its turn and leases workers as the picture does. |
| GET | `/sky/cutout` | `survey` (an `id` from the list), `ra` and `dec` in ICRS degrees, `fov` (image width in degrees, 0.02 to 180), optional `width` and `height` in pixels (64 to 2048, default 1024) and `rotation` in degrees east of north. A cached image answers `200 image/jpeg`. A miss starts one fetch and answers `202` with `Retry-After: 1`; poll the same URL. A failed fetch answers `502` with the reason for about a minute. |

Cutouts are tangent-plane JPEGs cached under `<cache>/director/sky/` by
survey, center, field, size and rotation, so a framing session that returns to
the same view works without the network. The server only ever calls the one
provider with an allowed HiPS identifier and bounded sizes; it is not a URL
proxy. Imagery is attributed to its survey in the response list and remains a
composition aid, not evidence of pointing, transparency or coverage.

## Automatic workload policy and exchange

These experimental routes use the existing rig/database identity. Commissioning
is interactive editor access only; paired credentials and PATs cannot approve
a policy. The commissioning UI is not implemented yet.

`GET /api/director/v1/rigs/{rig}/workload-policy` returns the policy or null.
`PUT` on that route uses:

```json
{
  "coordinator_instance_id": "<instance UUID>",
  "expected_revision": 0,
  "policy": {
    "rig_id": "<rig UUID>", "catalog_id": "<catalog UUID>",
    "client_id": "<paired client UUID>", "profile_id": "<NINA profile UUID>",
    "profile_revision": 2, "configuration_id": "<reviewed configuration ID>",
    "project_ids": ["<active Director project UUID>"],
    "enabled": true, "revision": 1
  }
}
```

The new revision must equal `expected_revision + 1`. Up to 128 distinct active
projects are allowed. A changed reviewed profile/configuration requires a new
policy. All compiled goals must belong to the allowlist; activating an unrelated
project does not expand authority. Disabling intake does not erase issued work
or retroactively stop a disconnected executor.

Paired `POST /rigs/{rig}/workloads/request` takes `coordinator_instance_id`,
`catalog_id`, a durable `request_id` UUID, `configuration_id`, and
`execution_mode` identifying the executor's supported behavior. Prepared mode
requires one target. Local sequence mode accepts multiple targets for the
on-rig Rust core to prioritize using live NINA constraints; native sequence
hooks own target setup. Both refuse rotation and Director-owned
centering/dithering before a new grant is stored. The `*_v2` variants add Moon
rules; `prepared_target_v3` and `local_sequence_v3` also accept observing policies.
`native_single_target_v1` accepts one target with native preparation and
`native_imaging_v1` accepts multiple targets. Both native modes accept dithering,
Moon rules and observing policies; requested rotation requires centering enabled.
The client additionally requires its configured rotator connected. These modes
do not bypass reviewed equipment identity, commissioning, one-shot launch, or
local safety/geometry checks. Historical retry replies are
also checked against the requested capability. Local target switches do not
require a workload request or coordinator check-in. Persist the
UUID before sending. The response data contains `request_id`, `state`,
`workload`, and `retry_after_seconds`. `issued` returns a workload containing
the unchanged allocation envelope, `released: false`, and null `ledger_id` and
`terminal_sequence`. `waiting` returns null workload and a 30-second retry
delay; it grants no launch. Retrying a released UUID returns its original
allocation and terminal ledger/cursor, with state `released`. Only after
validating that history may a client advance its request UUID. The separate
`allocation/start` remains one-shot and must never be retried on an ambiguous
response. An unreleased grant blocks a different request UUID even after expiry.

Paired `POST /rigs/{rig}/workloads/release` takes `coordinator_instance_id`,
`catalog_id`, `allocation_id`, `ledger_id`, `terminal_sequence`,
`operations_quiescent: true`, and `parked: true`. These last fields are executor
attestations, not remote verification of a physical mount. The native client
must finish hooks, stop dispatch, verify no active preparation or unresolved
capture, park successfully, and deliver the complete feed before calling.
The server also validates the consumed launch, exact event identities,
contiguous feed and settled capture transitions. Release returns the workload
with `released: true`, the ledger and terminal sequence. Exact retries are
safe; different terminal proof conflicts. Sealed feeds permit exact duplicates
but refuse additional events. Failed or uncertain sessions require future
explicit reconciliation, not this clean-completion path.

Successors preserve spent attempts and pending saved credit. They do not grant
fresh rejection retries, reset goal caps, accept ungraded images, or refresh
material equipment changes. The prepared-target plugin still supports one
target with sequence-owned centering/focus/guiding/flip operations. Multi-target
automatic execution, grade feedback, budget increases, recovery UI and
collaboration are unfinished. History stops intake at 4096 grants per rig;
there is no automatic pruning that could erase outstanding authority.

## Contention and recovery

Storage runs off the asynchronous HTTP worker. The metadata store is SQLite in
WAL mode with one writer and a pool of read-only connections. Reads (plans,
framing, rig profiles, feasibility, mosaic, marks) are served from the pool at
once, beside any write and beside one another; they never queue behind a
write or answer busy for one. Writes take the single writer in turn; one that
has waited twenty seconds for it answers `503` with `Retry-After: 1`, which the
browser retries. The plan list reads each rig database on a read-only
connection with no gate held and builds the list on a pooled reader. It takes
the writer only to record something new (a rig, plan, link, first drafts or
header optics), and opens a rig database for writing only to add its missing
identity table, committed at once, so N.I.N.A. never waits behind it. A rig's
header search, which can scan every image folder, runs outside every gate and
runs again only once more frames arrive. Work that binds or writes the rig
databases (new rigs on the plan list, rig binding, adoption, activation) has a
gate of its own so it does not hold the store. A canceled HTTP request may still commit its already admitted
transaction. Use the same create identity on retry, or GET after an ambiguous
rename result. Errors do not return filesystem paths or raw SQLite diagnostics;
detailed failures are logged locally.
