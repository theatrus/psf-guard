# Find a setting

Open **Settings** from the header menu. On a desktop, choose a page in the
grouped sidebar. On a phone, choose the same page from **Settings section**.
Only the selected page loads its controls.

| Group | Pages |
|---|---|
| **Databases & rigs** | **Overview**, each database and its pages, **New / import** |
| **Presets** | **Processing setups**, **Exposure templates**, **Sites** |
| **Processing** | **Calibration**, **Stacking** |
| **Performance** | **CPU & memory**, **GPU**, **Workers** |
| **Storage & backups** | **Folders & limits**, **Backups**, **Reference catalogs**, **Offline sky maps** |
| **Exports & integrations** | **Export defaults**, **PixInsight**, **AstroBin**, **Alerts** |
| **Review** | **Grading & display** |
| **Server & access** | **Server**, **Users**, **Agents (MCP)** |

Pages depend on the connection and your permissions. Planning enables
**Exposure templates** and the planning tabs of **Rig setup**. **Rig setup**
also appears without planning for an editor who can manage databases, to pair
the Sync plugin. **Sync** appears when you have a database and an editor
account. **Alerts** appears for an editor; see [Night alerts](ALERTS.md).
**Server** configures the desktop app's server connection.
The web interface shows **Users** and API tokens when server login is
enabled. Instances without accounts show **Agents (MCP)**. The desktop app
also offers its own worker controls under **Workers**.

## Find controls that moved

- **Setups** is now **Presets → Processing setups**. Your saved setups,
  default choices and setup names are preserved. The processing editors
  still offer **Apply setup** and **Save as…**.
- **Exposure templates** is under **Presets**. Templates remain reusable
  across rigs; moving the page does not change any rig's exposures.
- **GPU** moved from **Stacking** to **Performance → GPU**. GPU settings
  still apply to PSF Guard processing, including stack builds on workers.
- Processor shares and **Processing memory** are under **Performance →
  CPU & memory**. A worker computer still allocates its own CPU and memory;
  server resource limits do not become per-worker limits.
- Export defaults, PixInsight and AstroBin have their own pages under
  **Exports & integrations**.
- **Storage** is now **Storage & backups → Folders & limits**.
- **Catalogs** is now **Storage & backups → Reference catalogs**, for
  downloaded astronomy data such as solver indexes and Gaia colors.
- **Offline sky maps** is on **Storage & backups**, shown when planning is
  on. It installs, moves and removes the whole-sky maps Planning's framing
  view draws without a connection, and chooses the folder they are kept in.
  See [Offline sky maps](DIRECTOR.md#offline-sky-maps).
- **Processing tools** is on **Processing → Stacking**. It lists every
  provider of a processing step with its state: the RC-Astro tools, Seiza's
  noise model, Seiza's sharpen model and ONNX Runtime. It downloads ONNX
  Runtime and each Seiza model when you click **Download**, and stores the
  path of an ONNX Runtime you installed. See [Seiza's noise
  model](STACKING_PREVIEWS.md#seizas-noise-model) and [Seiza's sharpen
  model](STACKING_PREVIEWS.md#seizas-sharpen-model). **Check license** verifies this server's account and license status with
RC-Astro; see [Check a
worker's RC-Astro license](REMOTE_WORKERS.md#check-a-workers-rc-astro-license).
- **Where work runs** under **Performance → Workers** is now labeled
  **Processing steps** instead of **RC-Astro tools**. It keeps your
  choice and covers every provider.

## Open a database

Choose a database by name in the left pane. Its name opens the database overview. **Rig setup**, **Database & files**, **Import**
and **Sync** appear beneath the database name. On a phone, choose
the database in **Settings section**, then choose its page from the same
control. The selected page includes the database name.

- **Overview** shows the database and image-folder paths and links to its
  calibration library.
- **Rig setup** shows equipment, field of view, the selected observing site,
  scheduling limits and planning connections. Sites are shared: edit them
  under **Presets → Sites**, then choose a rig's **Planning site** in
  **Rig setup → Site**. **Rig setup → Plugins** pairs both N.I.N.A. plugins.
  Each database is one rig. Without planning, **Rig setup** shows only the
  Sync plugin.
  - **Plugins on this rig** shows each plugin **On** or **Off**, and what it
    does: the Sync plugin's scheduler sync, whether the Director plugin may
    take work, and, in a row of its own, whether **Image uploads** are on.
  - Below it, each part has its own card: **PSF Guard Sync**, **Image
    uploads**, and, with planning, **PSF Guard Director**.
  - The **PSF Guard Sync** card follows the Director plugin's: **Pair** and
    **Scheduler sync**. Each part shows whether it is on. **Scheduler sync**
    has **Turn on** or **Turn off**, which applies at once. It covers paired
    Sync plugins only; other PSF Guard servers and the remote API key have
    their own switch under **Sync**.
  - **Image uploads** serves both plugins: the Sync plugin sends frames from
    its upload instruction, and the Director plugin sends the frames it
    captures. **Turn on image uploads** needs a **Receive folder**, not a
    pairing; each plugin still needs its own. Changes to the receive folder
    or folder layout need **Save upload settings**.
  - Under **Pair**, each paired Sync plugin shows when it last connected
    and which plugin version it reported. A note identifies a client whose plugin is too old
    to add new projects to its N.I.N.A. profile itself. Update that plugin
    in N.I.N.A.: until then, PSF Guard sends new projects under the profile
    the plugin last reported, and N.I.N.A. hides them when PSF Guard knows
    no profile.
  - For a rig with no Director plugin, list its filters under
    **Rig setup → Optics → Filters**. Type one name per line, as N.I.N.A.
    spells it, or click **Use this database's filters** to copy the names
    its templates and frames use. When a plan uses a template whose filter is
    not on the list, the plan editor and the activation preview warn you.
    Leave the field empty to skip the check.
  - A filter wheel the Director plugin reports replaces the typed list.
    Director then also accepts the one filter on the wheel with the
    template filter's bandpass, so a template for `Ha` runs on a wheel
    filter named `H-alpha`.
- **Database & files** contains database paths, image folders and maintenance.
  Click **Edit database** to change the name and paths. **PSF Studio
  files**, in the same form, shows the folder that stores this database's
  PSF Studio pictures and exports, and moves them to another folder; see
  [Where the server keeps PSF Studio files](STACKING_PREVIEWS.md#where-the-server-keeps-psf-studio-files).
- **Import** contains editable scan rules, automatic-import settings and
  import previews. Exclusion and include patterns are editable directly;
  there is no separate Edit step.
- **Sync** configures the selected database's Target Scheduler connection and
  transfers. Transfers use the opened database as their local endpoint. Peers
  and credentials remain shared. The Sync plugin's pairing and incoming uploads
  are on **Rig setup**; **Open Rig setup** goes there.
  - **Remote PSF Guard** lists the servers this one syncs with. To add one,
    generate a pairing code on that server, click **Add peer** here, and
    enter its URL and the code. This server exchanges the code for its own
    credential. For a server too old to pair, enter its remote API key in
    the same field.
  - **Other PSF Guard servers** shows which servers may sync with the
    selected database. **Generate server pairing code** makes a code for one
    server; it works once and expires after an hour. Each paired server
    shows when it paired and when it last synced, and **Remove** cuts off
    that server alone. **Sync** has **Turn on sync for other servers** or
    **Turn off sync for other servers**, which applies at once and leaves
    the Sync plugin's switch alone.
  - **Remote API key**, in the same card, is one shared key for scripts,
    and for a PSF Guard server or Sync plugin too old to pair. The card
    shows when the key was last used. A new key is shown once, then saved
    with **Save key**. **Remove key** deletes it; paired servers and plugins
    keep working.

The shared **Overview** lists databases and staged transfer previews. Each
preview acts on its recorded database and endpoints. Choose **New / import**
to create a database from image folders, import a local database, or connect
N.I.N.A. through PSF Guard Sync. Plugin onboarding opens the new database's
pairing controls directly. The pages use the same saved IDs and permissions.

For **Data Transfer**, the opened database receives **Merge databases** and
sends **Send planning** or **Send reviewed grades**. Choose the other endpoint,
check **Source** and **Destination**, then click **Preview changes** before
applying. Changing databases discards this form's obsolete preview without
retargeting unrelated staged previews or an applied job.

![Databases listed directly in the Settings navigation](images/rig-database-settings/rig-databases-desktop.png)

## Set shared defaults and database overrides

Open **Review → Grading & display → Quality analysis** for **Analyze new
frames as they arrive**, **Measure quality on the calibrated copy**, and
manual quality-analysis actions. Grading and scoring appear before quality
analysis; display preferences follow it.

Open **Processing → Calibration → Calibrated copies** for **Pair calibrated
and registered copies with their lights**. Shared defaults apply to newly added
databases. Already configured databases keep their previous choices as explicit
overrides, including choices that matched the old built-in defaults.

Each page has **Global settings** and **Databases**. Expand a
database to review its values. Click **Override global setting** to set a
value for that database, then click **Save database**. Turn
**Override global setting** off and save to use the shared value. A shared
change affects only databases that inherit that setting. It does not replace
another database's explicit choice. Save controls and unsaved-edit warnings
work separately for defaults and each database.

The database rows, override counts, On/Off selectors and inherited-value
labels use the same controls as the rig overrides in **Calibration**.
Choose **Use global settings for all fields**, then **Save database**, to
reset all fields shown in that database editor.

Turning automatic analysis on also queues frames already waiting for quality
analysis. Pairing changes apply to future imports and pairing scans. Changing
the quality source takes effect when quality analysis next measures a frame;
the cache still distinguishes raw and calibrated sources. Raw image files
remain unchanged.

Open **Exports & integrations → AstroBin** for shared filter IDs and the
**Database filter maps** below them. A database's matching filter/date entry
replaces the shared ID. The maps retain their existing scope and storage.

## Configure imports

Choose a database, then open **Import** directly beneath its name.
**Scan rules · Saved** starts collapsed. Manual imports use those saved
rules without opening or saving the editor again. Expand the section to edit **Exclude** and
**Include only** patterns, header requirements, target matching and the
minimum exposure here. **Automatic import** controls its schedule, frame
types, new targets and background analysis. Click **Save import settings**
to apply your changes and collapse the filters. Unsaved changes must be saved before an import can run.

When creating a database from image folders, the **Scan rules** fields offer
all the same file filters in a collapsed **Scan rules · Defaults** section. PSF Guard applies them to the first scan and saves
them for future imports. You can edit them later on that database's **Import** page.

For a manual import, click **Preview import**. The preview lists which frames
would attach to existing targets and which projects would be created. It also
shows files excluded by scan rules or .psfguardignore. Choose folders and frame
types, **Skip processed files** or **Include frames from other rigs**, then
click **Update preview** if you change those choices. Click the green **Import**
button with the frame count to confirm. The preview adds no images before
that confirmation. Background quality analysis is optional for this import;
its checkbox does not change the global analysis defaults.

![Manual import with saved filters collapsed](images/rig-database-settings/manual-import-desktop.png)

![Manual import preview before confirmation](images/rig-database-settings/manual-import-preview-desktop.png)

See [Import new frames automatically](IMPORTING.md#import-new-frames-automatically).

## Keep edits when navigating

When you choose another Settings page or database,
Settings asks before discarding unsaved form edits. Choose **Keep editing**
to return to the form. Choose **Discard changes and
switch** to open the requested page without saving those edits. **Close**
also asks before discarding unsaved changes.

Shortcuts from the Library, calibration reports, processing cards and Sky
still open the requested page, rig or catalog package. A shortcut without a
selected database opens the parent list first. If an explicitly selected
database is no longer registered, Settings shows that problem and lets you
return to the list; it does not select a different database. Saved settings keep
their existing scope and permissions: account preferences follow the
account, server settings apply to that server, and desktop worker settings
apply to the computer running the app.

## Save changes and close Settings

Each form has its own Save control, or applies a change immediately as its
help text explains. Click **Close** in the header to leave Settings. **Close**
does not save changes. Database results and unsaved-edit warnings appear
below the header when needed. The desktop app also offers **Open logs** in
the header.

Most saved settings apply immediately. These changes need a server or app
restart:

- **Server & access → Server:** after you save a different port, click
  **Restart server** to use it. The same control appears when the desktop
  server could not start. The restart waits for running work to finish,
  then reloads the interface. The general restart control has been removed
  from the other Settings pages.
- **Storage & backups → Folders & limits:** after you save a new cache,
  stack or calibration folder, click **Restart now** in the desktop app.
  This restarts the whole app so PSF Guard can move files before opening
  the catalogs. A browser user needs the server operator to stop and start
  PSF Guard. WBPP folder changes apply to new runs after saving.

Save or discard unsaved form edits before restarting. See
[Storage folders](STACKING_PREVIEWS.md#disk-use) for how
PSF Guard moves existing files.
