# PSF-Studio: an interactive, non-destructive image editor (proposed)

Status: proposed (2026-11-24). Nothing here is built. This record collects
the decisions made so far, the design they lead to, and the work to
investigate first. Current stack and color preview behavior lives in
[Project stack previews](../STACKING_PREVIEWS.md); the current color pipeline
is described in
[Color previews and channel processing](color-channel-processing.md).

## Goal

Turn the stack preview and its processing into a full interactive editor:

- pre-processing before the stack;
- layers that combine any set of bands, with masks and adjustments;
- painted masks and manual tweaks;
- a saved history of edits;
- every edit non-destructive, with results cached to files because memory is
  limited.

Performance and responsiveness are the main reason PSF-Studio exists. A
design choice that makes a slider or a brush lag is the wrong choice.

## Decisions made

These came from the project owner and are not open for the investigation to
change. Raise a conflict; do not work around one.

| Subject | Decision |
|---|---|
| Purpose | Responsiveness first. See [Responsiveness targets](#responsiveness-targets). |
| Shell | PSF-Studio is a native GPUI application. The web UI gets no layered editor. |
| Web UI | Keeps automatic previews, the processing forms and saved setups, on the shared engine. |
| Automatic previews | Move to the new engine, with good defaults. One pipeline, not two. |
| Catalogs | Studio is the next step of the stack and preview flow, but works without a PSF Guard catalog. It can save back to PSF Guard, and the same engine renders the result there. |
| Own masters | A person can bring their own masters into a document. |
| Bands | More than SHO and RGB: NII, He II and others, all handled the same way as layers. |
| Masks | Interactive manual masking, painted masks and manual tweaks, with undo, redo and saved history. |
| Step view | A view that moves forward and backward through the applied transforms, separate from history, to inspect what each step does. |
| Steps | A person can add a step where it matters. |
| Reuse | A layer from an earlier pass can be duplicated into the final assembly. |
| Remote use | Important, but only to serve images: sign in, fetch, work. It need not run in a browser. |
| Large mosaics | Must work. Loading a whole image at once is not always possible. |
| MCP | The editor must be drivable by an MCP client. |
| Launch | PSF Guard starts Studio. Studio is bundled with the PSF Guard desktop installer. |
| Documents | Several documents per project, one per processing attempt. |
| Export | Layered PSD/PSB export is wanted ("maybe"). |
| Color | The canvas is color managed on the display it is shown on, using that display's profile. |
| HDR | HDR is for high-brightness displays and is delivered as AVIF, most likely with Display P3 primaries. A document made for HDR is edited while shown in HDR, and has a fallback for displays that are not HDR. |

## What exists today

- **Step caching.** Each processing step (deconvolution, BlurXTerminator,
  NoiseXTerminator, star removal, prepared color inputs) is stored as its own
  file. Its key is built from its settings, its inputs and the algorithm
  version. Source stacks are never rewritten. See
  [Output, caching, and invalidation](../STACKING_PREVIEWS.md#output-caching-and-invalidation).
- **A fixed pipeline.** The order of steps is written in code.
  `src/server/stack_preview/color.rs` and the files under
  `stack_preview/color/` hold one color pipeline; `stretch.rs`,
  `rc_astro.rs`, `narrowband.rs`, `emission.rs` and `color_calibration.rs`
  hold the rest.
- **Fixed bands.** `StackColorRole` has seven values: Luminance, Red, Green,
  Blue, Ha, Oiii, Sii. `StackNarrowbandPalette` lists the palettes, including
  `ForaxxSho` and `ForaxxHoo`.
- **No live editing.** Every change is **Apply processing**, a queued job, and
  a PNG.
- **GPU use.** Seiza runs debayering, detection, resampling and rejection on
  the GPU through wgpu (`crates/psf-stacking/src/stacking/gpu.rs`). There is no
  display-side GPU rendering.
- **MCP.** `src/server/mcp/` has stack tools but cannot return image content.
- **Cache janitor and budgets.** `stack_preview/janitor.rs` and
  `cache_budget.rs` remove cached files within a disk budget.

## Architecture

Three parts are independent of any UI:

1. **Engine crate.** The document model, graph evaluation, cache keys, tiles
   and pyramids, and the heavy operations, which call Seiza. PSF Guard's
   server and Studio both link it.
2. **Command layer.** Every edit is a named command with typed parameters.
   Studio's controls and the MCP tools both call these commands and nothing
   else.
3. **Render crate.** The light operations as wgpu shaders. It does not depend
   on GPUI, so another native toolkit could use it.

New image algorithms (curves, masks, blends, tiled forms of existing steps)
belong in Seiza crates, following the rule in the contributor guide.

### The document

A document is a versioned graph of typed nodes.

- **Sources.** A stack from a PSF Guard catalog, or an imported master (FITS,
  XISF, TIFF, read through `crates/psf-studio-core/src/image_io.rs`). Imported
  masters are registered onto one reference grid with Seiza.
- **Chains.** An ordered list of steps on a source. A person can insert,
  reorder, turn off or remove a step at any position.
- **Layers.** A layer has a source, a stretch, adjustments, a mask, a blend
  mode and an opacity. Layers and groups form the final assembly.
- **Masks.** Masks are nodes: luminance range, hue range, star mask (from a
  star removal output), gradient, and painted strokes.
- **Types.** Each connection has a type: linear mono, linear RGB, display RGB
  or mask. The engine refuses a step whose input type is wrong, such as a
  tool that needs linear data placed after a stretch, and the editor explains
  why.

Outside a catalog, a document is a project folder with the document, its
history, mask strokes and a cache. Sources are referenced by path and
fingerprint. In a catalog, PSF Guard stores the document in a PSF Guard-owned
table, never in a Target Scheduler table. A project can have several
documents; one is marked current and its render is the one the card shows.

### Bands

A band record replaces the fixed roles: a name, a center wavelength, a
bandwidth and a kind (line, continuum or broadband). NII, He II, H-beta and
S III are band records like any other.

Every band is the same kind of layer: a mono source, a stretch, a color
assignment and a blend. A palette (SHO, HOO, Foraxx, RGB, LRGB) is a preset
that creates a group of band layers with named slots. Continuum subtraction
pairs a line band with a continuum band.

### Heavy and light operations

| Class | Examples | Where it runs | Cached |
|---|---|---|---|
| Heavy | stacking, background extraction, deconvolution, noise reduction, RC-Astro tools | a tracked job, as today | a file on disk, keyed by settings, inputs and algorithm version |
| Light | stretch, curves, saturation, color assignment, blend modes, mask application | a GPU shader, on every frame | not cached |

Heavy operations follow the existing rules for
[background jobs](background-jobs.md): a tracked job, a priority, leased
workers, and no heavy work in a request handler.

A heavy step previews on a full-resolution crop that the person places. A
downscaled proxy would misrepresent these steps, because their result depends
on pixel scale. Preview results are cached by their settings, so moving a
slider back is immediate. Committing the step runs the whole image as a job.

### Tiles and pyramids

Tiles are part of the first engine milestone, because large mosaics cannot be
loaded whole. A 600-megapixel mosaic with three float channels is about 7 GB
for one layer state.

- Each heavy result is stored as tiles with a pyramid of reduced levels.
- The viewer loads the tiles for the visible area at the matching level. Its
  memory follows the screen size, not the image size.
- Heavy steps work out of core: in tiles with overlap, within the processing
  memory budget. A global model, such as a background surface, is fitted
  across the whole image and then applied per tile.
- Statistics for auto-stretch and histograms come from a reduced level.
- A neighborhood step uses padded tiles, and its radius scales with the
  pyramid level, so a blur looks the same at every zoom.
- Painted masks rasterize per tile from the stored strokes.
- Export streams tile by tile.

### Step view

The step view is separate from history. It changes no settings.

- Select a step in any chain, and the canvas shows that chain's output at
  that step. Later steps remain in the document.
- Inspection modes: before and after (split or toggle), the amplified
  difference, and the step's mask as an overlay.
- A step before the stretch is shown through a temporary display stretch that
  is not part of the document. The same stretch is used for before and after.
- A slider on the viewed step updates that view live.

For this, every step's output has a stable identity, and the pyramid is built
for each heavy step, not only for the end of a chain.

### Reusing earlier passes

Any step's output can be a layer source in the final assembly: the starless
image before noise reduction, the stars image from star removal, a band
before sharpening.

- **Linked:** the layer follows the step. A later change to that chain
  reaches the layer.
- **Frozen copy:** the layer keeps the pixels as they were, stored as a file
  with a record of its origin.

A linear output used in the display-space assembly gets a stretch on its
layer. A layer cannot use an output that depends on that same layer. The
cache janitor must keep every output that a document links to or has frozen.

### History

History is an append-only log of commands per document, with undo, redo and
named snapshots. It is saved with the document. Each brush stroke is one
entry. A batch of commands can be one entry. Each entry records who made it:
a person, or an MCP client.

Stepping back is immediate while the cached files exist, and costs a
recomputation after the janitor has removed them.

**As built (2026-11-28).** The history is the document's text before each
edit, up to 200 edits, with each edit in a few words (`studio/app/src/
panels/history.rs`). Until 2026-11-28 it lived only in memory, so a picture
opened again had nothing to undo. It is now kept in a file beside the
document, `NAME.history.gz`: the edits to undo, the edits to redo and the
document they lead to, compressed (a dozen edits of a 12 kB document are
about 2.5 kB). Studio writes it a second after the last edit and as it
quits, and reads it when the picture opens. Each edit keeps the whole
document, so 108 edits of a 22 kB document are 2.4 MB of text before it is
compressed. A thread of its own writes the file a second after the last
edit, and the activity list shows “saving the history” while it does.
Quitting and exporting a workspace write it at once, after any write under
way. When the document has changed
where no history was kept, such as on another computer, the document the
history led to becomes one more edit to undo, "Changed outside this
history", and nothing is left to redo.

A save to a server sends the history file with the revision, as a file
with the role `history`; opening a revision that has one puts it beside
the document before the picture opens, in place of this computer's. A
history that cannot be sent or fetched does not hold up the save or the
open. Named snapshots were built on 2026-12-04 (see
[Keep a snapshot](../../studio/README.md#keep-a-snapshot)).

**Who made each edit (2026-12-06).** Each edit records its maker, a person
or the MCP server, and the history file keeps it as `by` (absent for a
person, so a file from before reads as a person's edits). While Studio
answers a request from the control socket, edits are recorded as the MCP
server's; what a person changed before the request is recorded first, as
theirs. An edit that a request starts and Studio finishes later, such as a
file layer still being read, is recorded as a person's. The History panel
marks an MCP edit **MCP**. A list over the canvas shows the MCP server's
edits as they arrive, with the actions that are not edits (Undo, Redo,
snapshots, tool runs, export); a person hides it, and the next edit shows
it again (`studio/app/src/panels/mcp_feed.rs`). The control socket's `mcp_edits`
returns the list and History with each edit's maker, and `scroll_tree`
scrolls the tree to History.

### Painted masks and manual tweaks

- A stroke is stored as a vector: points, radius, hardness, and whether it
  adds or subtracts. Coordinates are on the reference grid, so strokes stay
  aligned when a stack refreshes.
- The GPU rasterizes strokes into the mask.
- A manual tweak, such as a local brighten, is a painted mask with an
  adjustment.

### Pre-stack processing

Frame selection, calibration choice, rejection and drizzle are settings on a
catalog source node. Changing one makes a new stack revision through the
existing build line. The edits after it are kept and evaluated again. An
imported master has no pre-stack settings.

### MCP

The MCP tool list is generated from the command definitions, so a new step
type needs no extra MCP work. An MCP edit is a history entry and can be
undone like any other.

An MCP client also needs:

- **The document:** chains, layers, parameters, band records, and which steps
  are out of date or still running.
- **Pixels:** a rendered view of the final image or of any step, at a chosen
  size or crop; the before and after pair or the difference for a step.
- **Measurements:** per-channel statistics, a histogram, background level,
  noise, and star count and size.
- **Jobs:** a heavy command returns a job reference; the client can read its
  state or wait for the result.
- **Batches:** several commands applied as one history entry.

The tools exist in two places. PSF Guard's MCP server works on documents
saved to a catalog, rendered by the server's engine. Studio offers the same
tools for the open document; that local MCP is off until the person turns it
on. The MCP edits documents and starts renders. It does not delete source
files or masters, and it exports only to allowed locations.

### Launching Studio from PSF Guard

1. **Open in PSF-Studio** on a stack or color card creates a document for the
   project, or opens the most recent one. A new document starts from the
   card's current processing.
2. PSF Guard issues a one-time ticket that lasts about a minute. The
   `psf-studio://` link carries the server address, the document id and the
   ticket. No long-lived token appears in a URL.
3. Studio exchanges the ticket for its own session with that server.
4. Studio fetches proxies first, then full-resolution tiles as needed.
5. Saving writes the document and its render back to PSF Guard.

| Where PSF Guard runs | How Studio starts | How Studio gets images |
|---|---|---|
| Desktop app (Tauri) | the app starts the bundled Studio directly | reads the cache files from disk |
| Server on the same machine, in a browser | the link | reads from disk when paths and fingerprints match, otherwise downloads |
| Remote server, in a browser | the link | downloads over the signed-in session |

A browser cannot detect whether the link has a handler. The button therefore
opens a dialog with two actions: **Open in PSF-Studio**, and
**Download link file**, which saves a small file that Studio opens through
its file association. The dialog also links to the Studio download.

From Studio, a person can sign in to a PSF Guard server, browse its projects
and stacks, and open one without a link. “Connecting Studio to a PSF Guard
server” proposes how.

#### Connecting Studio to a PSF Guard server (built 2026-11-27)

**Today.** Studio reaches a server only through the `psf-studio://` link or
`psf-guard studio --server … --token`. The link carries no credential, so
PSF Guard shows **Open in PSF-Studio** only on servers without sign-in. On a
server with sign-in, a person has to create an API token in Settings and
pass it on the command line, where every user of the computer can read it
in `ps`.

**Goal.** A person adds a server in Studio once and signs in once. After
that, Studio lists the server's databases, projects, targets and stacks,
opens one, and saves the document and its output back to the project (see
“Saving Studio documents to PSF Guard”). **Open in PSF-Studio** works on
every server and uses the same connection.

##### What a person does

1. In Studio, choose **File › Connect to PSF Guard…** and enter the server's
   address. The start page has the same action.
2. Studio checks the server's sign-in status.
   - On a server without sign-in, Studio connects at once.
   - On a server with sign-in, Studio shows a short code such as `KQ7-M4P`
     and opens the server's **Connect PSF Studio** page in the default
     browser.
3. In the browser, the person signs in if they are not already, checks that
   the page shows the same code, and clicks **Allow**. The page then says the
   browser tab can be closed.
4. Studio stores its token in the system keychain and lists the server's
   databases.

**Sign out** in Studio revokes the token on the server and deletes it from
the keychain. Settings › **API tokens** in PSF Guard lists each connection as
“PSF Studio on <computer>”, with when it was last used. **Revoke** there
signs that Studio out; Studio then shows the server as signed out and offers
**Connect again**.

##### Why approval in the browser

| Option | For | Against |
|---|---|---|
| Approve in the browser with a code (proposed) | Studio never handles a password. It keeps working if the server adds another sign-in method. The person approves on the server's own page. | A new page and three endpoints. |
| Username and password in Studio | No browser step. | Studio handles passwords, then has to mint a token from the session. |
| Paste an API token | Works today. | Secrets copied by hand. An editor's token is easy to paste where a read-only one would do. |

Pasting a token stays as an advanced option in the connect window, for
servers whose browser page cannot be reached from the Studio computer.

Studio's credential is a user's API token, not a paired client (`psfrc_`).
A paired client belongs to one catalog and may call only the sync API.
Studio needs what the signed-in person can see, in every database, with
that person's role.

##### What PSF Guard adds

- `POST /api/auth/studio/connect`, open without sign-in and rate-limited
  apart from `/api/auth/login`, so starting connects never blocks a person
  from signing in. A pending connect is kept for at least three minutes
  however many others start. Studio sends its computer name. The server returns
  a secret connect id, a short user code, the approval page's address, an
  expiry ten minutes away and a polling interval. The server keeps pending
  connects in memory, as it keeps pairing codes.
- The **Connect PSF Studio** page at `/studio/connect?code=…`, in the React
  app. It needs a signed-in session. It shows the computer name, the code
  and what Studio may do: “Read projects, targets and stacks. Save Studio
  documents and their output to projects.” It has **Allow** and **Deny**.
  **Allow** posts the code to `POST /api/auth/studio/approve` over the
  session.
- `POST /api/auth/studio/token`, which Studio polls with the connect id. It
  answers pending, denied or expired, or returns the token once with the
  approving person's username and role. The connect id stops working after
  that answer.
- The token is a `psfg_` API token owned by the approving person, labeled
  “PSF Studio on <computer>”, with a new **Studio** scope. **API tokens**
  shows it as a Studio connection. The scope allows every read the person's
  role allows, and the Studio document writes when the person is an editor.
  Nothing else: a Studio token cannot grade frames, change plans, sync,
  import or manage databases, so a token lost with a laptop cannot either.
  The server checks the scope per route, as it checks `read_only` now.
- A person with a read-only account can still connect. Studio then opens
  targets and saves documents on this computer only, and says so in the
  document's title bar.
- `psf-guard studio` reads the token from `PSF_GUARD_TOKEN` before
  `--token`, as `psf-guard sync` reads `PSF_GUARD_SYNC_TOKEN`.

##### What Studio adds

- **A server list** in Studio's settings file: address, display name,
  username, role and when it last connected. The file holds no secrets.
- **The token in the system keychain**: the macOS Keychain, Windows
  Credential Manager, or the Secret Service on Linux, through the `keyring`
  crate, one entry per server address. Where no keychain is available,
  Studio keeps the token for the session only and asks again at the next
  launch.
- **An Open from server window**: server, then database, project and
  target, then the target's stacks by channel, with the date, the frame
  count and whether the stack is ready. It reads `GET /api/databases`,
  `GET /api/db/{db}/projects`, `GET /api/db/{db}/projects/{id}/targets`,
  and the color stack list that `psf-guard studio` already reads. A target
  without built stacks explains that and opens its stack page in PSF Guard.
- **Opening** ran `psf-guard studio --server --db --project --target
  --folder --name --no-open` until 2026-11-28, with the token in
  `PSF_GUARD_TOKEN`. That downloaded every channel stack, about 200 MB a
  channel with its clipping map, on every open. Studio now fetches the
  stacks itself (`studio/app/src/server/target_open.rs`):
  - It asks the server for the target's current stacks and compares each
    one's job, group and revision with the picture's `sources.json`.
  - When none changed and the store, its record and the document are
    there, the picture opens as it is: no download and no preparation.
  - A stack another picture on this computer holds at the same revision,
    such as another document of the same target, is linked from that
    picture's sources folder and not downloaded.
  - Only the remaining stacks are downloaded, with progress, then the
    reference frame's plate solve unless the folder has this revision's.
  - The store is then prepared in Studio (`local_tools::prepare`), with
    the document's tools run on this computer. A new picture's document
    is named after the target.

  Timed against a stand-in server with M 27's six 104 MB stacks: a
  reopen after one stack was rebuilt downloaded that one stack, and a new
  document of the same target downloaded none.
- **Recent targets** from servers on the start page.

##### The link on servers with sign-in

- When Studio already has a connection to the link's server, it opens the
  target with that connection. The link needs nothing more.
- Otherwise the link carries a ticket. PSF Guard mints it over the session
  when the person clicks the button: one use, about a minute. Studio trades
  the ticket at `/api/auth/studio/token` for a token, as if the person had
  approved a code.
- Before Studio contacts a server that is not in its list to connect, it
  asks “Add <server> to PSF Studio?” and goes on only on **Add and open**.
  A link can come from anywhere, and a link to someone else's server would
  otherwise connect Studio to that server without the person choosing it.
  Only after **Add and open** does Studio trade the link's ticket or start
  a code connect.
- A link with no ticket to a server Studio is not connected to, such as one
  opened with a middle click, is checked first, so the question can say
  whether the server has sign-in. On a server with sign-in, **Add and
  open** starts the code connect, and Studio opens the target once the
  person allows the code. On a server without sign-in, **Add and open**
  adds the server and opens the target.

##### When something goes wrong

- **The server answers 401**: the token was revoked or has expired. Studio
  shows the server as signed out, keeps open documents open, and offers
  **Connect again**.
- **The server answers 403**: the person's account is read-only, or the
  role changed since connecting. Studio keeps the document on this computer
  and explains that saving to the server needs an editor's account.
- **The server cannot be reached**: the server list keeps the last listing
  and offers **Try again**.
- **The code expires** before approval: Studio offers a new code.
- **The wrong account approved**: Studio shows the username it connected
  as, so the person can sign out and connect again.

##### Security

- No long-lived secret appears in a URL or on a command line. The connect
  id never leaves Studio, and the user code alone cannot collect the token.
- Approval needs a signed-in session and a same-origin request, like other
  session requests.
- A user code has about 40 bits and lasts ten minutes. The server limits
  wrong codes per session and new connects per address.
- PSF Guard records each connect, approval, denial and revocation in the
  remote audit log.
- For an `http://` address other than this computer, Studio warns that the
  token travels unencrypted.

##### Order of work

1. PSF Guard: the Studio token scope, the connect endpoints, the approval
   page, and Studio connections in **API tokens**. Tests cover approval,
   denial, expiry, single use, rate limits, revocation, and a Studio token
   refused on routes outside its scope.
2. `psf-guard studio` reads `PSF_GUARD_TOKEN`.
3. Studio: the connect window, the keychain, the server list and the
   signed-out state.
4. Studio: the Open from server window and opening a target.
5. Saving to the server, in the order “Saving Studio documents to PSF
   Guard” gives.
6. Tickets in the link, and the button on servers with sign-in.

##### Decided (2026-11-27)

- **A Studio token renews while it is used:** each use moves its expiry to
  90 days later, so a connection in use does not lapse. One left unused for
  90 days expires.
- **A target without stacks:** Studio says the target has no channel stacks
  and offers **Build stacks in PSF Guard**, rather than failing when it
  prepares the picture. Built: Open and links check for stacks before
  fetching and show the offer; the button opens the target's Stacks page
  (`#/stacks?db=&project=&target=`). The server has no request that builds
  a target's channels from defaults alone (the page and automatic refreshes
  assemble one), so Studio does not start the build itself.

##### Open questions

- Does the desktop app's bundled Studio need a connection? Proposed: no.
  The desktop app passes cache files on disk, as it does now, and the
  bundled Studio saves documents through the desktop app's own store, the
  one a server uses.

#### Saving Studio documents to PSF Guard (built 2026-11-27)

This replaces the follow-up asked for on 2026-11-25, “PSF Guard records
Studio documents”, and covers what it listed.

**Goal.** A person's work in Studio belongs to the project. Another computer
that opens the project's document shows the same picture, and the project
page shows what Studio made. PSF Guard keeps the person's edits and the
output. It does not keep what Studio can compute again.

##### What PSF Guard keeps, and what it does not

| Kept on the server | Not kept: Studio computes it again |
|---|---|
| The document: stages, steps and settings, layers, groups, palettes, crop, headroom and recipe | The tile store (`.pgtiles`) and its pyramid |
| Painted masks, heals and shared masks, which the document already holds as strokes | Downloaded channel stacks and clipped maps |
| The files the picture's file layers show, such as one an external editor saved | Tool results: star removal, Seiza models, deconvolution |
| Exports a person saves to the project, each with the document revision it came from | Derived planes, stretched stars and the GPU's textures |
| A preview image for lists | Prepared-store records and partial files |
| What the document was made from: the target, its channel stacks and their source fingerprints | Analysis and histogram samples |

A file layer's file is kept because nothing else holds that work: Studio
cannot make it again. Tool results are not kept even though some take
minutes, because the document holds every setting they need. Another
computer runs them again when it opens the document, as Studio does now when
it opens a document beside a new store.

##### What a person does

- **Opening a target** from the Open from server window, or with **Open in
  PSF-Studio**, lists the target's documents first: name, who last saved it,
  when, and its preview. **New document** starts one from the default flow,
  as now. Opening the most recent document is the default.
- **Studio saves to the server as it saves to disk now**: a few seconds
  after edits stop, and when the document closes. The title bar shows
  “Saved to <server>”, “Saving…”, or “Saved on this computer only” with the
  reason.
- **Export** has **Save to the project** beside **Save to this computer**.
  The project page lists saved exports with the document revision they came
  from.
- **Open in external editor** works as now. When the editor saves, Studio
  reads the file and also uploads it, so the document opens with the edit on
  another computer.
- **File › Save to PSF Guard…** puts a document opened from files on a
  project and target the person chooses.

On PSF Guard's side, the project's stack page lists the project's Studio
documents, each with its preview, **Open in PSF-Studio**, and its saved
exports. **Delete** removes a document, its revisions and the files only it
uses, after a confirmation that lists them. A document whose steps are all
PSF Guard's can also be saved as a Color processing setup, because it reads
back as one.

##### How the server stores a document

- **Where.** Each database has one Studio folder, with a folder per
  document in it: `<Studio folder>/<document id>/`, and the files in
  `<Studio folder>/files/`. The default Studio folder is
  `studio-documents/<db slug>/` beside the database registry. Settings can
  choose another folder per database (`studio_dir` on the registry entry);
  see “The Studio folder and moving it”. The folder is not a cache
  directory, so cache cleanup never removes it. Nothing is written to the
  Target Scheduler database. When a database's slug changes, its default
  folder is renamed with it, after the registry was saved with the new
  slug: a save that fails leaves the folder under the old slug. If the
  rename fails, the registry keeps the old folder as the chosen one.
- **A chosen folder that is missing** is not created. While a folder a
  person chose is not there, as when its drive is not connected, every
  route below `/studio-documents` answers 503 with a message that shows the
  folder, and `GET /studio-home` returns the same message as
  `folder_error`. Only the default folder is created when it is missing.
- **The record**: the document id, its name, the project and target, the
  channel stacks it was made from with their source fingerprints, the
  current revision, who saved each revision and when, and the color card it
  started from (kind, palette, crop and star settings). `studio-run` takes
  the card as options today because the document has no place for it.
- **Revisions.** Each save writes the document JSON as a new revision. The
  server keeps the last 50 revisions and every revision an export or an
  edited file refers to. A person can open an earlier revision from the
  document list.
- **Files** are stored once by content hash (SHA-256): the edited file,
  the image files a picture's layers show, exports and previews. A revision
  lists each file it uses as `{ role, sha256, name }`, so Studio fetches a
  file by its hash and reads what it is for from the record. The server
  keeps no list of roles: Studio chooses them, and a role is any line of
  text up to 64 characters. A file may be up to 8 GB. Uploading a file the
  server already has costs one request.
- **How long a file is kept.** A file stays while a kept revision, a
  revision's preview or an export uses it. Dropping a revision beyond the
  last 50 removes a file only when no kept revision of any document and no
  export uses it. A file no revision uses yet is kept for an hour, the time
  between an upload and the save that uses it.
- **Writes** go to a temporary file and are renamed into place, as other
  generated files are.

##### The Studio folder and moving it

`GET /api/db/{db}/studio-home` returns the folder in use, the default
folder, how many pictures, exports and bytes the folder holds, and a move
that is running or stopped. Settings shows it under **Database & files ›
Edit database › PSF Studio files**. The routes that change the folder need
`--allow-database-management`; a Studio token cannot call them.

Choosing another folder moves the files. PSF Guard moves them and does not
read two folders, so a database's pictures are always in one place.

A move covers only the store's own layout: each folder that has a document
id as its name, with its contents, and each file in `files/` that has a
SHA-256 as its name. The preview's counts, the copy, and the removal from
the old folder all read that layout and nothing else, so any other file or
folder in a Studio folder stays where it is. The steps:

1. `POST /studio-home/preview { folder }` counts the files and bytes the
   move would copy, the files the new folder already holds with the same
   contents, and the files it holds with other contents (conflicts). It
   writes nothing. A folder that cannot be used is refused with a message
   that shows the folder and the reason: a relative path, a folder the
   server cannot create or write to, a folder inside the folder in use or
   around it, another database's Studio folder, a folder that overlaps an
   image folder of any database, or one that overlaps the server's cache,
   stack or calibration folder. The message shows the folder it overlaps.
   A blank folder means the default one, which is not checked against image
   and storage folders. A move does not start while the folder in use is a
   chosen one that is missing.
2. `POST /studio-home/move { folder }` starts a job, with a row in the job
   line. The move does not start while there is a conflict or too little
   free space.
3. The job copies every file to the new folder through a temporary file
   that is renamed into place. The old folder is only read, stays whole and
   stays in use: Studio opens pictures from it. A save, an upload, a rename
   or a delete is answered 503 until the move ends, so no file is written
   to the old folder after the copy passed it.
4. When every file is copied, the job writes the new folder to the
   registry and switches the running server to it while it holds the lock
   every Studio document request takes. A request reads one whole folder or
   the other.
5. The job removes from the old folder each of the store's files that the
   new folder holds with the same contents, then the store's temporary
   files (`files/.incoming-<32 hex>` and `.<name>.<32 hex>.saving` in a
   document's folder), then the store's folders left empty, then the old
   folder itself if nothing is left in it.

A file already in the new folder is never overwritten. A file under
`files/` with the same name and size is the same file, because its name is
its hash; a record or a revision is compared byte by byte.

The job keeps a journal at `studio-documents/<db slug>.move.jsonl` beside
the registry: the old and new folders, then one line for each file before
the job writes it. `POST /studio-home/move/stop` ends the job after the
file it is copying. After a stop, a failure or a server restart, Settings
offers two actions:

- **Finish move** (`POST /studio-home/move` with the same folder) copies
  what is missing, and copies again a record that a save changed since.
- **Undo move** (`POST /studio-home/move/undo`) removes from the new folder
  the files the journal lists, and the store's folders the move wrote in
  that this leaves empty. A file that was there before the move is not in
  the journal and stays. An undo and a move of one database do not run at
  the same time.

If the server stops after the switch, the journal's new folder is the
folder in use, and **Remove old copies** finishes step 5. A database's slug
cannot change while a journal exists.

##### Endpoints

All below `/api/db/{db}/studio-documents`, which the Studio token scope
allows:

- `GET ?project=&target=`: the documents of a project or target.
- `POST`: a new document, with its first revision. Studio chooses the
  document's `id` and keeps it in the picture's link before it sends the
  create. A create sent again with that id, after its reply was lost,
  answers the document the first one made; it answers 409 when another
  save came after it.
- `GET /{id}` and `GET /{id}/revisions/{revision}`: the record and a
  revision's JSON.
- `PUT /{id}` with the revision the save started from. When another save
  arrived first, the server answers 409 with the newer revision. Each
  revision records the SHA-256 of its text: a save sent again after a lost
  reply, whose text is the current revision's and whose base is the one
  before it, is answered as saved.
- `HEAD` and `PUT /files/{sha256}`: check for a file, and upload it. The
  server checks the hash and limits the size.
- `GET /files/{sha256}`: download a file.
- `POST /{id}/exports`: record an uploaded export against a revision.
- `DELETE /{id}`: delete a document, only with a session or an editor's
  Studio token.

##### Two computers, one document

- **A save that started from an older revision** gets 409. Studio keeps the
  person's edits and offers **Save as a copy** or **Open the newer version**,
  which discards this computer's unsaved changes after a confirmation.
- **A revision saved elsewhere while a picture is open in Studio** is
  found before the next save. When Studio's window comes to the front, and
  every minute while it is there (`follow_newer_revision`, on the tick the
  server save runs on), Studio reads the document's record on its own
  thread. A newest revision after the link's is kept as
  `ServerSave::newer`, and the top bar shows `NewerRevision::line()`:
  “Changed in PSF Guard by ana” for a revision whose `saved_from` is
  `PSF Guard web`, “Changed on Dome PC by ana” otherwise, with **Open the
  newer version**. Studio does not replace the open picture. A check that
  cannot reach the server changes nothing and is made again later.
- The document list shows when a document was saved from another computer in
  the last few minutes, so two people see that they are both editing it.
  The server does not lock documents.

##### Offline and failures

- When the server cannot be reached, Studio keeps saving on this computer
  and uploads the newest revision when the server answers again. It uploads
  only the newest, not every save in between.
- A file upload that fails is tried again. The revision that names it is
  saved only after the file is on the server, so a revision never refers to
  a missing file.

##### When the stacks change

The server may build a target's stacks again with more frames. When Studio
opens a document whose stacks' fingerprints differ from the record's:

- **The stacks are the same size and registration**: Studio opens the
  document with the new stacks and says that they changed.
- **The size or registration differs**: masks, heals and the crop are in
  document pixels and would be misplaced. Studio explains that, and offers
  **Open with the new stacks** or **Cancel**. Studio cannot offer the old
  stacks, because the server does not promise to keep a stack after it is
  built again.

##### Order of work

1. The document store, its record and revisions, with tests for atomic
   writes, revision conflicts, retention and deletion.
2. Files by hash, with tests for a wrong hash, the size limit and a file
   kept while a revision uses it.
3. Studio: save to the server and open from it, the title bar's save state,
   and offline uploads.
4. The edited file and exports, and the project page's document list.
5. Stack fingerprints and the changed-stacks message.
6. Save as a Color processing setup.

##### Open questions

- Are 50 revisions per document right, and should the server also limit the
  space one document's files use?
- Should **Save to the project** be the default for exports on a document
  that came from a server?
- Should the preview be rendered at every save, or only at close and export?
  Proposed: at close and export, from the canvas, so a save stays small.

#### What is built, and how it differs (2026-11-27)

Built as proposed, with these differences:

- **Where to connect.** **PSF Guard** in Studio's top bar opens a panel over
  the canvas, not a File menu item: servers and the address field, then
  databases, projects, targets and the target's documents in columns.
  **Save this picture to the target** in the panel stands for **File › Save
  to PSF Guard…**.
- **Signing out.** A Studio token cannot reach token management, so
  `POST /api/auth/studio/disconnect` lets it revoke itself.
- **Records of connects.** Connects, approvals and sign-outs go to the
  server's log, not the remote audit log, which is per database and about
  sync. **API tokens** shows a connection as “PSF Studio connection”, without
  when it was last used: recording each use would write the registry on
  every request.
- **The token** renews as it is used: once a day at most, the server moves
  its expiry to 90 days later in memory at once and writes the registry
  beside the request (`studio_renewal`, `ServerAuth::keep_token_expiry`).
- **Saving** happens five seconds after edits stop. Quitting or closing the
  window saves at once and waits up to 15 seconds for the server; GPUI
  gives a quit handler only 200 ms, so Studio's own loop holds the quit.
  Opening a revision saves nothing: the link marks it as opened, and the
  text Studio reads it as counts as sent.
- **The preview** is 1024 pixels on its long side, with HDR highlights
  rolled off above 0.8. An export's is made from the export's pixels and
  stored with the revision the export came from. A save sends one at most
  every ten minutes, and always on quitting: the GPU draws the final
  picture once from the pyramid level a fitted view would use and reads it
  back (`Renderer::preview_picture`), because the CPU renderer has no
  reduced-resolution mode. The save waits up to five seconds for it, then
  goes without one. It is drawn even while the window shows nothing.
- **Earlier revisions.** Choosing a document in the panel lists up to 12
  earlier revisions under it. One opens as a picture of its own
  (`<target>-<id>-r<n>`), linked to the newest revision, so its edits save as
  a new revision after the newest and edits to the newest copy stay put.
- **Two computers.** Each save sends the computer's name; the revision
  keeps it (`saved_from`, at most 64 characters). Studio's list says a
  document may still be open on another computer when that computer saved
  it in the last ten minutes. The web list shows the computer too.
- **Names.** A picture from stack files is named from OBJECT, never from a
  file's hash (`is_generated_name`: 16 or more hex digits, perhaps with
  " (copy)"); a hash name shows as “Untitled picture” and takes the
  target's name when the picture is put on or opened from a target.
  Studio renames in the top bar as an edit, and a save sends the name only
  when it differs from the server's name as the link last saw it
  (`ServerLink::name`), so a rename on the project page
  (`PATCH /studio-documents/{id}`, no revision) is kept and taken in.
- **Changed stacks.** A record's stacks keep the frame they were
  registered to and their size. Opening compares them with the target's
  stacks: the same frame and size open with a note; another frame or size
  asks first.
- **The project's document list** sits under **Stacks** on the stacks page,
  with previews, exports to download, **Open in PSF Studio** (the link
  names the document), **Save as a Color setup** and **Delete**. Saving as
  a setup reads `GET /studio-documents/{id}/processing` and saves through the
  existing setups API, so the editor check stays where it was.
- **Exports** go to the project when **Also save to the project** is on,
  which it is for every picture from a server.
- **The control socket and `psf-studio-mcp`** can connect, browse, open,
  save a picture to a target, resolve a conflict and sign out.

Found while testing: macOS ties a Keychain item to the program that wrote
it. A Studio build that is not signed with the same identity, such as each
development build, asks for Keychain access to the token the last build
kept. Signed releases keep access.

#### Rendering a picture on the server (built 2026-11-29)

PSF Guard's server renders a Studio document with the code PSF Studio's
export uses. The owner's decisions: the server runs the tools itself,
through its workers; a tool it lacks is left out and listed, never drawn
differently in silence; the CPU render is the reference, and a preview is
that render reduced; the newest request for a preview wins.

**What the server runs, and what it cannot.**

- **The store**: `psf_studio_core::prepare::prepare_store`, in process, as
  `psf-guard studio-sources` runs it. The stacks are read where they are in
  the stack store: the record's stack fingerprints are found among the
  target's current channel stacks (one-shot-color channels and WBPP masters
  among them) by job and group, or by filter when the channel was built
  again as another job. The Linear tools and deconvolutions run on the
  server's workers (`WorkerTools`). Red, green and blue are calibrated
  against Gaia from the reference frame's plate solve, which the job takes
  from the server's cache or solves.
- **Tools after the Linear stage**: `late_tools::run_step` on the server's
  workers, each on the image the tools before it leave. RC-Astro's tools,
  GraXpert and Seiza's models run where a worker offers them.
- **The render**: `render::render_document` on the CPU, at full size.
- **A tool no worker offers** is not run. A Linear tool step is turned off
  in the copy of the document the store is prepared from, so the store's
  record leaves it out and the render lists it as “(not run)”. A late tool
  with no result is listed the same way. The rendered file's record keeps
  both lists: `not_drawn`, what the picture is without, and
  `tools_unavailable`, each tool with the reason. The server takes no tool
  result from PSF Studio.
- **A picture whose stacks the server lacks** cannot be rendered: one made
  from stack files on another computer, or one whose channel was removed.
  The routes answer 409 with the reason.
- **The GPU.** The server has nowhere to draw a live canvas. Seiza's GPU
  compositor needs no window, and the server's Seiza already uses wgpu for
  stacks; the scene crate's `gpu` feature is not turned on in PSF Guard
  yet. It would take turning on `seiza-compose/gpu` in the root crate,
  uploading the store's tiles as the canvas does (`Bands::gpu_inputs`, now
  driven by `studio/render`), and holding the result to the CPU render as
  the parity report does. An export and a preview stay on the CPU render
  either way.

**Where the files are.** Below `<cache>/<database>/studio/<document id>/`,
all of it made again when it is gone:

| File | What it is | Named by |
|---|---|---|
| `<store>.pgtiles`, `<store>.prepared.json` | The tile store and its record | The first 32 hex digits of the SHA-256 of the store's planned key (`planned_key`: each stack's job, group and revision, the Linear steps that run with their settings, continuum subtraction, the stretches kept in the store) and the Gaia photometry catalog's signature |
| `sources/` | The Linear tools' results, the plate solve of the first stack and the fitted backgrounds, which every store of the document is prepared from: a new store after a change to the Linear steps reads the tools' results and the solve kept here, so a tool whose image did not change does not run again | The document |
| `<store>.late/` | The late tools' results. When a store is written, the results its document's other stores kept are linked in: a result's name says what its image depends on, so one that still applies is found | Each by its step's identity |
| `renders/<key>.png`, `.tif`, `.fits`, `.xisf`, `.avif` with `<key>.json` | A rendered file and its record | The SHA-256 of: the store's key, the document without its name and without what a file layer records of another computer (for a preview, without its Export stage too), each layer file's hash and whether the server has it, each late tool's identity and whether it has run, `seiza_compose::OUTPUT_VERSION`, `psf_studio_scene::SCENE_VERSION`, the output (preview size or export format) and the place |
| `files/<sha256>.<extension>` | A layer file under a name its reader needs: a link to the Studio folder's copy, or a copy across volumes | Its content |

The store's name is not a second key: it is the store's own key without
what color calibration did, which is not known until the store is
prepared. The store's full key is read from the store and is part of each
rendered file's name. A tool's version is not part of a rendered file's
name; a tool's result is, by its identity and by whether it is there.

Every file is written beside its place and renamed. A rendered file is
served only with its record, which is written after it.

**Jobs.** Two per database, each a runner on `CatalogJobs` with a row in
the job line and Stop (`src/server/stack_preview/studio_render.rs`):

| Job | Does | Row |
|---|---|---|
| Preparing | The store when the cache has none, then each late tool without a result | **Preparing *picture***, then **Running *tool* on *picture*** |
| Rendering | One render of a prepared picture, and its file | **Rendering *picture*** |

- A request for a file the cache has is answered with it. Otherwise it
  joins the render job when the picture is prepared, and the preparing job
  when it is not; a prepared picture's requests go on to the render job.
- One picture is prepared at a time per database, and one is rendered at a
  time. A render does not wait for another picture's preparation.
- A preparation waits while builds of the target's channels are queued,
  running or being prepared, as a color composition does.
- A request is `Interactive` when a person asked (a draft, an export, or a
  page that says so), `Viewed` when a page shows the picture, and
  `Background` when the server renders a picture again after its stacks
  changed. A page's `priority=interactive` counts only from an account
  that may write Studio documents; a reader's request is `Viewed`. A
  person's holds the interactive guard. The others wait for a
  person's work before the store, before each tool and before the render,
  and their row says what they wait for.
- Workers are leased for each of those steps, and Seiza runs in a
  `ComputePool` of them. A tool's task runs on a worker while the job's
  thread waits and holds the lease.
- **The newest request wins, within a slot.** Two requests for the same
  document (a revision, or a draft by its hash), output and place are one
  request: the second joins the first and raises its priority. A slot is
  one output of one picture at one place, for the picture's saved
  revisions, or for the drafts one person posts. A newer request takes the
  turn of an older one in its slot that waits, in either job, and stops one
  that is rendering. The older request's status says it was replaced.
  - A draft and a saved revision are in different slots, and so are two
    people's drafts. A person's draft, the picture a page shows and the
    render after a channel build wait side by side, and all are rendered.
  - A request never takes the turn of a more urgent one, and never stops
    it. A page's request for revision 5 waits beside a person's request
    for revision 4.
  - Requests are ordered as they were made. A request that reaches the
    render job late, because its picture had to be prepared, does not take
    the turn of a newer request that was prepared already: the late
    request ends as replaced.
  - A request that repeats one whose job is ending, because it was
    replaced or stopped, waits for a new turn. It does not end with that
    job.
  - A preparation whose last request left goes on only while it writes
    the store the new request reads.
- Stop ends a preparation before its store is written, or ends the tool in
  hand; it ends a render before its file is written.

**Routes**, below `/api/db/{db}/studio-documents/{id}`:

| Route | Answers |
|---|---|
| `GET /render?revision=&draft=&size=&place=&priority=` | 200 with an sRGB PNG when the cache has it; else queues the request and answers 202, as every preview does while it is generated. `size` is `screen` (1,024 pixels on the long side), `large` (2,048) or `full`. `place` is `final` when left out, a place's word, or a place as JSON. `priority=interactive` when a person asked. |
| `GET /render/status` with the same query | Where the request stands (`ready`, `generating` or `error`), what the server is doing, and `not_drawn` and `tools_unavailable`. It queues nothing. |
| `POST /studio-documents/render/generation-status { requests: [{ document_id, revision?, draft?, place?, size? }] }` | Where several pictures' renders stand, in the order asked, for the shared preview poller: at most 200 a call. Each answer has `state`, `error`, `stage`, `detail` and `percent`. A request the status route would refuse is answered in its place with `state: "error"`, `refused` (the HTTP status: 404, 409 or 400) and, when something is missing, `missing: "draft"` or `"document"`. It queues nothing, and a reader may call it. |
| `POST /render { document, size?, place? }` | Renders a draft: 202, or 200 when it is rendered already, with the draft's hash, which the two routes above take as `draft`. The server keeps a picture's last four drafts in memory. |
| `POST /export { format, save_to_project?, revision?, draft?, place? }` | Writes the picture as `tiff`, `tiff32`, `png`, `fits`, `xisf` or `avif`: 202 while it is made, 200 once it is. With `save_to_project`, the file goes into the Studio folder and the document's record lists it with its revision, as an export PSF Studio uploads. |
| `GET /export` and `GET /export/file` with those fields as a query | Where an export stands, and its file. With `save_to_project`, the export is `ready` once the document's record lists it for that revision, and an export that could not be kept is an `error` with the reason. Revisions with the same pixels share one rendered file, and each is kept by its own request. |

404: a document, a revision or a draft that is not there. 409: a picture
whose stacks the server lacks. 400: a place, size or format that cannot be
read, a revision and a draft together, or a draft's export to keep in the
project. A reader may read, the batch status included; the draft render
and the export are writes, which the auth middleware allows an editor and
an editor's Studio token.

A failure's text may quote a folder or a file on the server. An account
that manages the server reads it in full. Any other account reads that the
server could not prepare, render or keep the picture, and the full text is
in the server's log.

**Formats.** A preview is an sRGB PNG at 8 bits. An export is FITS or XISF
as 32-bit floats in the working space, TIFF at 16 bits or as 32-bit floats
in the working space, PNG at 16 bits, JPEG at 8 bits, or AVIF as HDR. The
server writes the file with PSF Studio's writer
(`psf_studio_scene::export::write_file`), so its files are PSF Studio's: a
TIFF carries the working space's ICC profile, a PNG or JPEG is in the
document's `output_space` (Display P3 by default) with its profile, and a
FITS or XISF names the working space in a `COLORSPC` card. The profiles are
built with Little CMS in `psf_studio_scene::profile`, from Seiza's matrices
for each space.

**Cleaning up** (`studio_render/sweep.rs`). Once an hour, on the storage
budget's timer, and when a document's store is written, the server sweeps
the Studio cache. A document's stores other than the one its newest
revision is prepared into go once no render has read them for an hour,
with their late tools' results. The document's `sources/` folder stays
while the document does; the storage budget may cull it when none of the
document's stores is in use. A rendered file nobody asked for in
30 days goes, and a temporary file a stopped server left goes after a day.
A deleted document's folder goes with the document, and again in each
sweep. The storage budget culls stores, rendered files and copies of layer
files not used in the last 15 minutes, least recently used first, after
image previews and before stack checkpoints. A layer file is a copy only
when the cache and the Studio folder are on different volumes.

Neither the sweep nor the storage budget removes a store that a request
waits for or a job works on, in either job, nor that store's sources, tool
results or its document's layer files. A job also marks its store as used
before each tool and before the render.

**The web.** A project's stacks page shows the server's render of each
document's newest revision where it showed the uploaded preview, through
the shared preview poller, and says what the render is without. The page
with the tree comes next.

**Tried on the M 27 stacks** (2026-11-29, six inputs of 6248 × 4176, a new
picture's default document, no tool, an Apple M-series computer): the
picture is 6089 × 4004. Preparing the store takes about 7 s, and the store
with its record and sources is 2.3 GB. A render from the prepared store
takes 2 s. Peak memory of the whole run, a FITS export and a preview, is
4.6 GB. `a_real_picture_is_prepared_and_rendered` in
`studio_render/tests.rs` repeats it on any folder of stack files.

#### Editing a picture on the web (built 2026-11-29)

PSF Guard's page for a picture (`static/src/components/StudioPicture.tsx`,
at `/studio-picture/{id}`) shows the picture's tree, the server's render
of the selected row, and the row's controls. The owner's decisions: the
web edits what needs no canvas tool; the tree has the rows PSF Studio's
has, in the same order; a web edit is saved on an explicit **Save** as a
new revision; nothing locks, and a save from an older revision gets the
409 a save from PSF Studio gets.

**The edit commands.** `crates/psf-studio-core/src/studio/edit.rs` has
every edit the web makes, as `EditCommand`, and `apply_edits(document,
commands)` applies them to a copy through the document's own methods:

| Command | What it does |
|---|---|
| `set_step_setting { step, path, value }` | Sets the control at `path` of a step: see [One control schema](#one-control-schema-for-studio-and-the-web-2026-11-29). |
| `set_step_enabled`, `set_step_opacity` | A step on or off; the opacity of a step of a layer or of the picture. |
| `set_layer_enabled`, `set_layer_opacity`, `set_layer_blend` | A layer or a group shown, its opacity, how it blends. |
| `add_picture_step { operation, step?, layer? }` | Adds one of `addable_picture_steps()` on top of every layer with `starting_settings`. |
| `remove_picture_step { step }` | Removes such a step. |
| `set_hdr`, `set_headroom`, `set_knee` | The picture's HDR switch, headroom and knee. |
| `choose_recipe`, `choose_palette` | One of the recipes or palettes the inputs can fill. |
| `set_range_mask { of, from?, to?, softness? }` | The numbers of a mask by brightness. |
| `use_pixel_math_template { step, name }` | Writes one of `Document::pixel_math_templates` into a Pixel math step. |

A number is held to its control's range. A command that does not apply is
refused with the reason, and then no command of the request is applied.
`EditCommand::from_json` refuses a command that is not in the list and
names the commands there are and what PSF Studio edits (`EDITOR_ONLY`).
A recipe that shows stars is refused when the picture has no stars input:
PSF Studio adds the star removal tool and runs it.

The same commands applied to the same document make the same document: a
command that adds a step is answered with the ids it made, and applying
it again with those ids makes the same step.

PSF Studio's control socket has commands of its own for some of these
edits (`set_step`, `set_layer`, `set_headroom`, `use_recipe`,
`remove_step`). They also change what the window selects and start tools,
so they still call the document's methods themselves and not
`apply_edits`. The inspector's blend menu and its first-stretch test call
the methods the commands use (`Document::set_layer_blend`,
`Document::is_first_stretch`).

**The routes**, in `src/server/stack_preview/studio_render/web_edit.rs`:

- `GET …/{id}/tree?revision=|draft=` answers the rows of `tree_rows` with
  every input open; the page folds an input's rows. Each row has its name
  and words (`Row::name`, `Row::words` in `row_text.rs`, which PSF
  Studio's tree shows too), the place the render route takes for it, and
  what it can set: the ids of the controls it shows with their values
  (`shown_controls`, `control_value`), its opacity and blend, the numbers
  of its mask by brightness, the picture's HDR settings, and what PSF
  Studio edits of it. A step whose tool the server cannot run, or has not
  run yet, has a note. The picture's recipes and palettes are listed with
  the one in use. 200; 404 for a picture, a revision or a draft the server
  does not have; 400 for an id that is not one.
- `POST …/{id}/edit { base: {revision}|{draft}, commands }` applies the
  commands to the base and keeps the result as a draft in the store the
  render route's drafts are in, so the render, tree and save routes take
  its hash. It answers the hash, the commands as applied, the draft's tree
  and the keys of the rows that changed. It saves and renders nothing: the
  page asks the render route for the draft. 200; 400 with the reason for a
  refused command; 404 for a draft the server has forgotten.
- `POST …/{id}/save { draft, base_revision }` saves the draft through
  `StudioDocuments::save` as the revision after `base_revision`, by the
  signed-in user, with `saved_from` `PSF Guard web`
  (`studio_documents::SAVED_FROM_WEB`). 200 with the record; 409 with the
  record as it is when another save arrived first; 404 for a forgotten
  draft.

The tree is a read. An edit and a save are writes, which the auth
middleware allows an editor.

**A web save keeps the revision's files.** A revision lists the files it
uses: the picture's history, the files its layers show and a file an
editor saved. The store deletes a file no revision uses. The web page
changes none of these files, so the save route gives the new revision the
`files` list of the base revision, unchanged.
`a_save_writes_the_next_revision_with_the_base_revision_s_files` holds
this.

**Drafts.** The server keeps a picture's last four drafts in memory. The
page keeps the commands it has applied since the saved revision. When the
server answers 404 for a draft, the page posts those commands again with
the revision as their base, which makes the same draft under the same
hash, and goes on.

**The page.** A slider that moves sends its last value once it has rested
for a quarter of a second, and requests go one at a time, each from the
draft the one before made. The picture is drawn through the shared preview
poller with a `studio_render` descriptor that names the draft and the
place. The picture rendered before stays on screen until the new one has
loaded. A draft that changes only layers, the picture's steps or the HDR
settings reuses the prepared store; one that changes an input's step
prepares the store again.

#### Parity: what is guaranteed, and which tests hold it

The same document must give the same pixels in PSF Studio's export and on
the server, and nothing may be drawn differently without being listed.

**Guaranteed.** On one computer and one build:

- The same stacks and the same document prepare the same store: every
  plane of every level holds the same samples, bit for bit, under the same
  key.
- The same store bytes, the same document, the same layer files and the
  same tool results give the same 32-bit float output from
  `render_document`, bit for bit, each time, with any number of threads,
  and for any place of the tree.
- The server writes what `render_document` returns. Its FITS export has
  those samples, and its preview is those samples reduced by
  `export::write_preview_of_side`.
- Whatever the document asks for that the picture lacks is in
  `Rendered::not_drawn`, and so in the rendered file's record: a tool that
  has not run, a layer whose file is missing, a stretch Seiza refused, an
  Output stretch that is a layered stretch, and a step of an operation
  this build does not know, which a newer PSF Studio may have written.

**Not guaranteed.**

- *Across computers, processors or operating systems.* Another processor,
  another set of CPU features or another system's mathematics library may
  round differently, so a store or a render made elsewhere may differ in
  the last bits. A store is not compared across computers; the server
  renders from the store it prepared.
- *Across builds.* A release that changes a picture's pixels raises
  `psf_studio_scene::SCENE_VERSION`, or takes a Seiza release with another
  `seiza_compose::OUTPUT_VERSION`. Both are part of a rendered file's
  name, so the server renders the picture again.
- *With tools of another version.* An external tool (RC-Astro's, GraXpert,
  Seiza's models) may give another result in another version or on another
  computer. The server runs its own tools and takes no result from PSF
  Studio, so a picture with tool steps can differ between the two.
- *The canvas against an export.* The canvas is Seiza's GPU render of
  tiles held as half floats, with Output stretches and Texture resolved
  from 64 patches until the whole-picture measure corrects them. Seiza's
  tests hold its GPU render to its CPU render within their tolerance, the
  parity report measures the two on a real store (7e-4 at most on
  Sh2-157), and the correction's thresholds are 1/255 for a stretch and
  10% for the noise. The canvas is never bit for bit the export.
- *An export's file against the render.* A 16-bit TIFF or PNG, an AVIF and
  an 8-bit preview quantize the samples. FITS, XISF and a 32-bit TIFF
  hold them as they are.

**The tests.**

| Test | Holds |
|---|---|
| `rendered::tests::every_operation_of_a_document_has_a_drawing` (`crates/psf-studio-scene`) | `RENDERED` lists what a render does for each of `STEP_OPERATIONS`: drawn, prepared into the store, a tool whose result is read, or not drawn with the reason. Adding an operation to PSF Studio without an entry fails. |
| `parity_tests::each_drawn_operation_changes_the_picture` | For each operation marked Drawn, a document with one such step renders to other bytes than with the step off, with nothing listed as not drawn. |
| `parity_tests::a_step_that_draws_nothing_is_silent_only_when_it_is_known` | An unknown operation and a layered Output stretch are listed as not drawn. |
| `parity_tests::every_part_of_the_document_with_everything_changes_the_picture` | One document with every drawn operation, every blend mode, a group, a group that passes through, a clipped layer, painted, shared and range masks, heals (one with a stored match), a file layer, headroom, a turned crop, and stretched and reduced stars: each part changes the picture when it is taken away. |
| `parity_tests::the_document_with_everything_renders_to_the_pinned_bytes` | That document's render has the SHA-256 pinned for the kind of computer it runs on (`PINNED`), and a few pixels within 2e-3 on every computer. The digest changes only with a deliberate change to rendering, together with `SCENE_VERSION` or Seiza's `OUTPUT_VERSION`. |
| `render_tests::a_render_gives_the_same_bytes_each_time`, `…_with_any_number_of_threads` | The same bytes each time, and with thread pools of one, two and seven threads. |
| `studio_render::tests::parity_tests::the_server_renders_a_full_document_as_render_document_does` (`src/server/stack_preview`) | The server's FITS export and preview of a document with all of the above equal `render_document` called on the server's store, bit for bit, for the final picture, an input after a Linear step, a layer, a shared mask and a layer's mask. |
| `…::a_store_prepared_twice_holds_the_same_planes` | Two preparations of the same stacks and document hold the same samples. `a_real_store_prepared_twice_holds_the_same_planes` (ignored; set `PSF_GUARD_STUDIO_RENDER_STACKS`) repeats it on real stacks and prints what differs. |
| The scene builder's matches on `LayerSource`, `MaskRecord`, `BlendMode`, `StrokeMode` and the stage of a step | Each lists every variant, so a new one does not compile until someone decides how it is drawn. |

PSF Studio's export is not run in these tests: it calls `render_document`
with the store PSF Studio prepared, and the server's tests call the same
function with the server's. What the two programs can still differ in is
the store, when each prepared its own from the same stacks with tools of
different versions.

**Tried on the M 27 stacks** (2026-11-29, six inputs of 6248 × 4176, a new
picture's default document, no tool, an Apple M-series computer): the
server prepared the store twice in 13 s. The two stores hold the same
samples, bit for bit, in each of their 18 planes (six inputs, each after
background extraction, and each stretched) at each of five levels, under
the same key, and their records are equal.

### Remote use

The server serves tiles; Studio computes locally. For a large remote mosaic,
downloading the full data before a heavy step is slow. Two options to
investigate: running a heavy step on the server or its workers at Studio's
request, and fetching only the tiles a crop preview needs.

### PSD/PSB export

No Rust crate was found that writes layered 16-bit or 32-bit files. The Rust
port of `ag-psd` writes 8-bit only; PhotoshopAPI writes all depths but is
C++. The proposal is a small PSB writer of our own: 16-bit raster layers,
layer masks, groups, and the blend modes Photoshop shares. Adjustments are
baked into each layer. PSB is required for mosaics, because PSD stops at
30,000 pixels a side.

## Responsiveness targets

These are proposed starting numbers. The investigation should confirm or
correct them with measurements.

| Action | Target |
|---|---|
| Light-step slider on a 4K view | every display frame, under 16 ms |
| Brush stroke to visible mask | under 10 ms |
| Pan and zoom on a 600-megapixel mosaic | no blank tiles at normal speed; sharp within 100 ms |
| Heavy-step slider on the preview crop | first result within 1 s where the tool allows |
| Step view change, cached | under 100 ms |
| Open a document, local | proxy visible within 2 s |

RC-Astro tools will not meet the 1 s target; the crop keeps their wait
short.

## What to investigate first

Each item should end with a written result in this record: what was tried,
what was measured, and what it changes.

1. **GPUI canvas: go or no-go.** A wgpu canvas in a GPUI window showing a
   tiled, synthetic 600-megapixel, eight-band document, with one live stretch
   slider and a brush. Measure against the targets on macOS, Windows and
   Linux. GPUI's Linux renderer appears to be wgpu and a `gpu_canvas` hook
   appears to exist, but this is known only from third-party crate
   documentation (`gpui_interop`); verify it against GPUI's own source. If
   GPUI falls short, name the native toolkit that would use the same render
   crate.
   See [the result](#1-gpui-canvas-2026-11-24-macos-only-so-far).
2. **Pipeline parity.** Rebuild one section of `color.rs` as engine nodes
   with identical output and identical cache keys. This is the largest cost
   and risk in the plan: the automatic previews must move without changing
   results. Report how the rest of `color.rs` would divide into nodes.
3. **Crop preview loop.** One heavy step (Seiza deconvolution or the noise
   model) previewed on a full-resolution crop. Measure slider latency.
   See [the result](#3-crop-preview-loop-2026-11-24).
4. **Step view and tile keys.** Before and after on one chain, to settle how
   tiles and pyramids are keyed for intermediate outputs.
5. **Tile format.** Sample depth (half or full float), tile size,
   compression, and whether tiles can be mapped from disk straight to the
   GPU.
   See [the first result](#5-tile-format-2026-11-25-first-result).
6. **Out-of-core heavy steps.** Which Seiza operations already work in tiles,
   which need a tiled form, and how RC-Astro tools behave on a mosaic-sized
   file.
7. **Command layer shape.** Define the commands before the first editor
   control exists, and show an MCP tool list generated from them.
8. **PSB writer scope.** Confirm the minimum the format needs for 16-bit
   layers with masks, and whether PhotoshopAPI is worth binding instead.
9. **Color-managed display.** Show one image with an embedded profile
   correctly on a wide-gamut display and on an sRGB display, on macOS,
   Windows and Linux. Settle where the display transform runs: the operating
   system, from a color space set on the canvas surface, or the render
   crate's last shader step, from the display's ICC profile. Include moving
   the window between two displays, a 10-bit or float surface, and soft
   proofing. See [what is known](#color-management-what-is-known-2026-11-24).
   See [the result](#9-color-managed-display-2026-11-24-macos-numbers-only).
10. **HDR editing and AVIF export.** Edit one document while it is shown in
    HDR on a high-brightness display, and export it as AVIF. Settle:
    - what the document stores: where standard white sits in the stretch,
      and how far highlights may go above it;
    - how the canvas follows the display's headroom, which changes with the
      brightness setting, and what it shows on a display with none;
    - the AVIF encoding: Display P3 primaries with the PQ or the HLG
      transfer, at 10 or 12 bits;
    - the form of the fallback: an HDR file that each viewer tone-maps
      itself, or a standard image with a gain map, which fixes both
      renditions in the file. A gain map makes the standard rendition
      something the person edits too;
    - which Rust AVIF encoder writes those, and which browsers and systems
      show the result as intended.

## Investigation results

### 1. GPUI canvas

On Windows, the canvas presents to a swap chain of its own: half floats in
scRGB, which Windows shows in HDR and in the display's whole gamut. The swap
chain belongs to a DirectComposition surface that GPUI shows beneath the
window's content wherever the canvas's element is painted
(`composed_canvas.rs`). GPUI's own swap chain is 8-bit sRGB, so a canvas
drawn inside it is SDR. Upstream GPUI composites such a view only on macOS;
Studio pins a fork of Zed (`theatrus/zed`, branch `windows-native-view`)
that adds it to the Windows renderer. The render thread reads the display's
state once a second: SDR white is drawn at the display's SDR white level,
and the picture is mapped into Display P3 when the display is in HDR mode
and shows that gamut, into sRGB otherwise. A GPU without DirectX 12, a
window GPUI does not draw through DirectComposition, `--output srgb8`, and
Linux use the earlier path: wgpu renders into an offscreen sRGB texture, and
the render thread reads the latest frame back as BGRA for GPUI to draw. The
macOS path uses a native Metal surface. The measurements in this section describe the macOS
investigation on 2026-11-24.

The code and the result files are in
[`studio`](../../studio/README.md).

**Result of the macOS investigation.** A
GPUI window can host the tiled canvas and hold the display's frame rate. The
same canvas in WebGPU holds it equally well, so rendering speed does not
separate a native shell from a web one. Upstream GPUI has no way to host the
canvas on Windows or Linux; see
[What GPUI offers for a custom GPU canvas](#what-gpui-offers-for-a-custom-gpu-canvas).

#### What was built

- A render crate that depends on wgpu only. It draws a synthetic
  30,000 × 20,000 pixel (600-megapixel) document with eight bands. Tiles are
  512 × 512 with eight half-float layers, 4 MB each, in a seven-level pyramid.
  Worker threads compute tiles on request; the work stands in for decoding a
  tile and does not measure disk reads. The GPU keeps at most 2 GB of tiles
  and drops the least recently drawn first.
- One shader that stretches each band (black point, white point, midtone),
  assigns its color, sums the eight bands, and applies a painted mask. Brush
  strokes are stored as segments and drawn into the mask again on every
  frame.
- A GPUI app that shows the canvas beside a panel with one midtone slider per
  band, a brush, and pan and zoom.
- A web page that draws the same document with the same shader file through
  WebGPU, with tiles computed in Web Workers.
- A script that both play: 600 frames each of moving every band's midtone,
  painting, painting on top of 20,000 stored segments, panning at 1500 and at
  6000 screen pixels per second, and zooming from the whole document to 1:1.

#### What GPUI offers for a custom GPU canvas

Checked against GPUI's source in the Zed repository at commit `f98c2c1`.

- GPUI draws with its own Metal renderer on macOS, a DirectX 11 renderer on
  Windows, and wgpu on Linux and the web.
- **There is no `gpu_canvas` hook in upstream GPUI.** That hook belongs to a
  fork, published as `bite-gpui`, and `gpui_interop` is written for the fork.
  The fork shares a GPU texture with GPUI on Linux and Windows.
  `gpui_interop` lists macOS as not yet implemented.
- Upstream GPUI has `NativeView`, which places a platform view inside a GPUI
  window. GPUI composites the view beneath its own content, so GPUI elements
  can cover it. `NativeView::new` fails on every platform except macOS.
- Upstream GPUI also has `Window::paint_surface`, which takes a
  `CVPixelBuffer`. It exists on macOS and iOS only.

GPUI Kit does not change this. GPUI Kit (`gpui-kit` 0.11.0, with
`gpui-component` and `gpui-base`) is a component library on top of GPUI. It
builds on `gpui-pre` 0.3.14, a snapshot of Zed's GPUI, or on the `gpui-fast`
fork. Its windows and components run on macOS, Windows and Linux. Neither
GPUI build has a `gpu_canvas` hook, `NativeView` is macOS only in both, and
GPUI Kit has no component that shows an application's own GPU texture. The
separate `gpuikit` 0.9.0 crate builds on `gpui-unofficial` 1.14.2, which has
neither hook.

So the interface is portable and the canvas is the part that is not. GPUI
draws everything in a window itself, and what it lacks outside macOS is a way
to place pixels that another renderer drew.

The spike uses `NativeView`: an empty `NSView` whose layer wgpu owns. A
transparent GPUI element in front of the view receives the mouse, so GPUI
handles all input. The canvas therefore has its own GPU device, separate from
GPUI's.

Two build facts: GPUI needs Rust 1.100, and PSF Guard pins 1.99.1. GPUI's
macOS build runs Xcode's `metal` compiler unless the `runtime_shaders`
feature is on.

#### Measurements

Machine: Apple M4 Max, 128 GB, macOS 27.2.1, one 60 Hz display at 2×. The
canvas surface is 3840 × 2160 pixels in every run. Browsers: Chrome 157 and
Safari 27.2. A frame is late when it follows the previous frame by more than
20 ms; on this display a frame is due every 16.7 ms.

Late frames out of 600:

| Phase | GPUI, canvas drawn on GPUI's thread | GPUI, canvas drawn on its own thread | Chrome | Safari |
|---|---|---|---|---|
| Midtone of all 8 bands, whole document | 2 | 2 | 0 | 0 |
| Midtone of all 8 bands, 1:1 | 2 | 5 | 0 | 0 |
| Brush | 1 | 5 | 1 | 1 |
| Brush over 20,000 stored segments | 3 | 5 | 0 | 0 |
| Pan at 1500 px/s | 35 | 8 | 3 | 1 |
| Pan at 6000 px/s | 96 | 16 | 12 | 0 |
| Zoom from whole document to 1:1 | 27 | 4 | 3 | 1 |

The native runs time each frame with a clock when the frame is handed to the
display. The browser runs use the frame timestamps the browser supplies,
which are rounded to the display's refresh, so a native frame that is a few
milliseconds late counts and the same frame in a browser may not. Read the
columns as “no worse than”, not as a ranking.

Cost of one native frame at 3840 × 2160:

| Measure | Value |
|---|---|
| CPU time to choose tiles, encode and submit | about 1 ms median, 2 to 4 ms at the 99th percentile |
| GPU time for the mask and the eight-band composite | 0.6 to 0.8 ms |
| GPU time with 20,600 brush segments drawn again | 0.75 ms |
| Frame interval, every measured phase | 16.7 ms median, at most 20.7 ms at the 99th percentile |
| Time to compute one tile on a worker | 14 to 16 ms native, 23 to 37 ms in a Web Worker |

Tiles, in every run on both sides:

- No frame had a blank tile. The coarsest level stays loaded, and a tile that
  is not loaded yet is drawn from a coarser level.
- Panning at 1500 px/s, every visible tile came from its own level in every
  frame. At 6000 px/s, at most 5 tiles came from a coarser level, for at most
  6 frames.
- After a pan or zoom stopped, the view was sharp within 35 ms.
- After a jump to a part of the document that was not loaded, the view was
  sharp after 140 to 340 ms natively and 145 to 825 ms in the browsers. The
  longest time on each side was the first view after launch. That time is 40
  to 45 tiles of synthetic work, so the tile-format investigation decides
  the real number.
- During the continuous zoom, some tiles came from a coarser level in about
  85 of 600 frames natively, 90 in Chrome and 145 in Safari.

#### Against the targets

| Target | Finding |
|---|---|
| Light-step slider on a 4K view: every display frame, under 16 ms | Met. A frame costs about 2 ms of CPU and GPU time. With the canvas on its own thread, 2 to 5 frames of 600 were more than 3 ms late. |
| Brush stroke to visible mask: under 10 ms | The work takes under 2 ms, so a stroke is in the next frame. On a 60 Hz display the next frame can be 16.7 ms away, so the target as written cannot be met by any toolkit. Time from pen to screen was not measured. Proposed wording: “in the next display frame”. |
| Pan and zoom on a 600-megapixel mosaic: no blank tiles; sharp within 100 ms | Met for panning and for the end of a zoom. Not met after a jump to an unloaded area (140 ms or more with synthetic tiles). |
| Heavy-step slider on the preview crop: first result within 1 s | See [investigation 3](#3-crop-preview-loop-2026-11-24). |
| Step view change, open a document | Not covered yet. |

#### What this changes

1. **Draw the canvas on its own thread.** Drawn on GPUI's thread, each frame
   waited up to 15 ms for the display inside GPUI's paint, and tile uploads
   ran there too. Moving the canvas to its own thread cut late frames during
   a fast pan from 96 to 16. It also lets the canvas keep drawing while GPUI
   lays out the panel.
2. **Rendering speed does not decide native against web.** On this machine
   the web baseline was as smooth as the native canvas. The spike did not
   measure the places where the two differ: time from input to screen,
   reading tiles from local files against fetching them, memory limits in a
   browser tab, a heavy step computed in the same process, and output beyond
   8-bit sRGB. The crop preview and tile format investigations cover most of
   these and should compare both.
3. **Direct GPU presentation.** GPUI's `NativeView` provides a surface for
   wgpu on macOS. Windows presents a bitmap in GPUI. These were the
   alternatives considered for integrating a GPU surface on Windows
   and Linux:
   - the `bite-gpui` fork with `gpui_interop`, which does not cover macOS, so
     Studio would track a fork and still need `NativeView` on macOS;
   - a child window or surface of our own, created from the window handle
     GPUI exposes on every platform, written once per platform. This keeps
     upstream GPUI and GPUI Kit unchanged, and is the first path to try;
   - a hook contributed to GPUI. On Linux GPUI already draws with wgpu, so
     sharing its device is a small change there; Windows draws with
     DirectX 11 and needs a shared texture;
   - a toolkit that draws its interface with wgpu and lets an application
     add its own render pass on the same device, such as egui or iced. The
     render crate would be used unchanged. Neither was tried.
4. **A web shell has its own gap.** The PSF Guard desktop app shows the web
   UI in the system WebView. WebGPU ran in Safari 27.2 here; it was not
   tested in the app's WebView on macOS, in WebView2 on Windows, or in
   WebKitGTK on Linux.

#### Not done yet

- Canvas performance on Windows and Linux.
- Time from input to screen, which needs a real pointer and a camera or a
  latency probe.
- A check by eye of the GPUI panel over the canvas. The measurements ran in
  the GPUI window and the canvas was captured from the GPU, but this session
  could not take a screenshot of the window.
- A slower GPU. An M4 Max leaves about ten times the headroom the targets
  need, so these numbers do not show where an integrated GPU falls short.

### 3. Crop preview loop (2026-11-24)

The code is the `crop` crate in
[`studio`](../../studio/README.md), with
`web/crop.html` for the browser side.

**Result: the 1 s target is met with a wide margin, in process and through a
local server. The preview does not yet show what the committed step will
produce; that needs a change in Seiza.**

#### What was measured

The step is `seiza_deconvolution::deconvolve`, the fixed-PSF Richardson-Lucy
update PSF Guard uses today, on a 6144 × 4096 linear mono image cut from the
synthetic document. Same machine as investigation 1. All times are medians.

Time for one preview in process, with 32 pixels of padding on each side:

| Crop | 4 iterations | 10 iterations | 20 iterations | 50 iterations |
|---|---|---|---|---|
| 512 × 512 | 5.4 ms | 10 ms | 19 ms | 44 ms |
| 1024 × 1024 | 11 ms | 18 ms | 30 ms | 65 ms |
| 2048 × 2048 | 32 ms | 47 ms | 70 ms | 139 ms |

- PSF width matters little: a 1024-pixel crop at 10 iterations takes 18 ms at
  a FWHM of 1.5 pixels and 24 ms at 12 pixels.
- The whole 25-megapixel image takes 253 ms at 10 iterations.
- A setting seen before is answered from a cache of results in 0.3 ms, which
  includes converting 1024 × 1024 samples to half floats for the GPU.
- A 512-pixel crop is faster on 4 threads than on 16 (3 ms against 5.4 ms at
  4 iterations). A 2048-pixel crop is faster on 16. The preview should lease
  workers by crop size.

The same previews computed by a local HTTP server and fetched by a page,
which uploads each result to a GPU texture. The server sends half floats,
uncompressed. Overhead is the whole trip less the server's compute time:

| Crop | Bytes per preview | Overhead in Chrome 157 | Overhead in Safari 27.2 |
|---|---|---|---|
| 512 × 512 | 0.5 MB | 3.9 ms | 3.4 ms |
| 1024 × 1024 | 2 MB | 8.3 ms | 8.3 ms |
| 2048 × 2048 | 8 MB | 13.7 ms | 16.3 ms |

On one machine a web editor's preview is therefore about half a display
frame slower than an in-process one at 1024 pixels, and one frame slower at
2048. Over a network the 2 to 8 MB per preview is the cost that matters, and
it was not measured. Studio avoids it by computing on the machine that shows
the result.

#### Two findings about the step

1. **`amount` is a blend.** The result at any `amount` equals the input plus
   `amount` times the difference to the result at `amount` 1, to within
   1.2 × 10⁻⁷. The canvas can apply `amount` as a light step from one cached
   result, so that slider never runs the step.
2. **A crop does not match the whole image.** The step takes its noise floor
   from the range of the samples it is given, and scales flux over those
   samples. A crop has a smaller range than the whole image, so the same
   settings damp it differently. On the test crop the preview differed from
   the same pixels of the whole-image result by 13% of what the step
   changed, and padding did not help. When the crop was given the whole
   image's noise floor, 8 pixels of padding brought the difference to 0.01%.

#### What this changes

- **Seiza:** `deconvolve` needs a way to take the sample range, and the flux
  scale, from the caller, so that a crop and a tile use the whole image's
  values. The out-of-core form in investigation 6 needs the same change:
  tiles processed separately would otherwise disagree at their edges. Check
  every heavy step for statistics computed from its input.
- **Engine:** a heavy step's preview cache key includes the crop rectangle
  and the whole-image statistics the step used. A step declares the padding
  it needs.
- **Document:** `amount`, and any other setting that only blends a step's
  output with its input, belongs to the light path.
- **Memory:** the step holds about eight copies of its input as 32-bit
  floats. A 600-megapixel channel would need about 19 GB in one piece, so
  the whole-image run must work in tiles.

#### Not done yet

- A step that is slow enough to need the crop: the noise model and the
  RC-Astro tools.
- A preview that cancels the run in progress when the slider moves again.
  Each measurement here ran to completion.
- The preview shown in the GPUI canvas. This harness has no window.

### 5. Tile format (2026-11-25, first result)

The code is `crates/psf-studio-core/src/studio/store.rs`, with a measurement
program in the spike (`crop/src/bin/store_bench.rs`).

**Result so far: a plain, uncompressed tiled file with a pyramid is fast
enough and holds almost nothing in memory. Compression and mapping tiles
straight to the GPU are not yet tried.**

#### The format

One file per image.

- A short header in JSON: the image's shape and domain, the tile size, the
  sample format, a key for what the store was made from, and each level's
  size and offset.
- Then each level's samples, the image first. A level is stored tile by
  tile; a tile is 512 pixels a side, less at the right and bottom edges,
  with its samples row-major and channel-interleaved. A tile's offset
  follows from the level's size, so the file has no index.
- Each further level halves the one before it, leaving out samples that are
  not finite, so a registration border does not darken the pyramid. The last
  level fits in one tile.
- Samples are 32-bit floats, or 16-bit floats at half the size.

A store is written beside its final path and moved into place when it is
complete. A failed write removes the partial file and leaves an existing
store as it was.

#### Measurements

Same machine as investigation 1, internal SSD. The source is computed as it
is read, so the image is never in memory. Reads are from a file that was
just written, so they come from the system's file cache; a first read from
a cold disk was not measured.

| | 96 megapixels, 3 channels | 600 megapixels, 3 channels |
|---|---|---|
| Raw size as 32-bit floats | 1.1 GB | 6.9 GB |
| Store, 32-bit floats | 1.46 GB (1.33 times raw) | 9.2 GB |
| Store, 16-bit floats | 0.73 GB | 4.6 GB |
| Levels | 6 | 7 |
| Time to write, either format | 0.8 s | 5.0 s |
| Read a 1024 × 1024 crop, 32-bit | 1.4 ms | 1.6 ms |
| Read a 3840 × 2160 view at full resolution, 32-bit | 10.8 ms | 13.5 ms |
| Read the whole top level | 0.1 ms | 0.2 ms |
| Peak memory of the process | 247 MB | 242 MB |

- **Memory does not grow with the image.** Writing a 6.9 GB image and
  reading from it peaked at 242 MB, most of it the 95 MB views the
  measurement asked for.
- **Read time does not grow with the image.** A crop takes the same time
  from a 96-megapixel store as from a 600-megapixel one.
- **16-bit floats are slightly slower to read** (1.8 ms a crop), because
  each sample is converted. They halve the file.

#### What this settles, and what it leaves

- Tile size: 512 pixels. Not compared with other sizes.
- Sample format: 32-bit floats for linear results, where faint signal
  matters. 16-bit floats are an option for display-referred results, with
  about three significant digits.
- The pyramid costs one third more disk.
- Still open: compression (a noisy linear stack compresses poorly, and it
  would end offsets that follow from the level's size); mapping tiles from
  disk to the GPU; a cold disk and a network share; and how the janitor
  counts stores against the disk budget.

### 9. Color-managed display (2026-11-24, macOS, numbers only)

The code is the `color` crate and the `--output` and `--working` options of
the app in
[`studio`](../../studio/README.md). Studio has since fixed its working space
to Rec. 2020 and dropped `--working`; see **Working space** under the
Finish stage.

**Result so far: the canvas can present a wide-gamut, floating-point,
color-managed surface on macOS at no cost in frame rate, and a shader step
can do the display conversion itself to within a quarter of an 8-bit level.
Nobody has yet looked at the screen with an instrument, and Windows and
Linux are untested.**

#### What the canvas surface offers on macOS

Read from wgpu 30 on the Pro Display XDR:

- Formats: 8-bit BGRA, 8-bit BGRA sRGB, 10-bit RGB with 2-bit alpha, and
  16-bit float RGBA.
- Color spaces for the 8-bit formats: sRGB and Display P3.
- Color spaces for 16-bit float: those two, plus extended sRGB (linear and
  encoded), extended Display P3, and BT.2100 PQ and HLG.

The app ran the full measurement script in four modes and read the Metal
layer's settings back from AppKit each time:

| Mode | Layer pixel format | Layer color space | Extended range |
|---|---|---|---|
| 8-bit sRGB | BGRA 8-bit | sRGB | no |
| 8-bit Display P3 | BGRA 8-bit | Display P3 | no |
| Float Display P3 | RGBA 16-bit float | Display P3 | no |
| Float extended Display P3 | RGBA 16-bit float | extended Display P3 | yes |

In each mode macOS converts from the layer's color space to the display's
profile, and does so again by itself when the window moves to another
display.

wgpu offers no setting for “the display's own profile, unconverted”. A
canvas that does the whole conversion itself on macOS would have to set the
layer's color space directly. That was not tried.

#### The conversion as a shader step

The render crate gained a display transform as its last light step. The host
builds it from two ICC profiles with a color engine; the render crate only
samples it. The check sends 65,536 colors through the shader on the GPU and
compares them with Little CMS converting the same colors directly, for four
working spaces (sRGB, Display P3, Adobe RGB, ProPhoto) and two display
profiles (Pro Display XDR and LG 27GN950). A quarter of the colors lie on
the faces of the color cube, where gamuts differ most. Differences are in
8-bit levels.

| Form of the transform | Mean | 99.9th percentile | Worst |
|---|---|---|---|
| 3D table, 65 nodes per axis, half float | 0.03 to 0.07 | 0.1 to 5.8 | 0.8 to 14 |
| Curve, matrix, curve; 32-bit float curves | under 0.004 | under 0.05 | 0.25, and 1.3 for one color |
| Curve, matrix, curve; half-float curves | 0.03 | under 0.19 | 1.7 |

- **A plain 3D table is not accurate enough.** It is right on average and
  wrong by up to 14 levels for saturated colors, because the target's curve
  is steep near black and a table of encoded values cannot follow it. Tables
  of 17 and 33 nodes are worse.
- **Curve, matrix, curve is exact enough,** and both display profiles here
  are of that kind. The curves need 32-bit float textures with linear
  filtering, which is an optional GPU feature; this Mac has it.
- A display profile built on a lookup table instead of curves, as some
  calibration tools write, still needs a 3D table, with shaping curves
  before and after it. That was not built.

Cost in the live canvas at 3840 × 2160: the transform adds 0.4 to 0.9 ms of
GPU time per frame (0.4 to 0.6 ms without, 0.8 to 1.6 ms with). A float
surface adds nothing measurable over an 8-bit one. The median frame interval
stayed at 16.7 ms in every mode. Late-frame counts varied more between
repeated runs than between modes, because two other programs were each using
a full CPU core during these runs; they do not show a cost of the transform.

#### Two findings that affect the design

1. **Color engines disagree near black.** Little CMS and macOS ColorSync
   agree to within rounding on the Pro Display XDR profile. On the 27GN950
   profile, whose curves are a plain power of 1.96, they differ by up to 4
   levels in dark channel values: for an sRGB value of 3, Little CMS gives 7
   and ColorSync gives 3. ColorSync appears to limit the curve's slope near
   black; that reading was not confirmed. Faint signal near black is what an
   astrophotographer stretches, so this is visible in exactly our images. If
   macOS converts for the surface and our own shader converts on other
   platforms, the same document will show different shadows on each.
2. **An 8-bit Display P3 surface clips.** Colors are cut to Display P3
   before the system converts them. For sRGB, Display P3 and Adobe RGB
   working spaces this changed no test color by more than one level on
   either display. For ProPhoto it changed 7% of the test colors on the Pro
   Display XDR (by up to 5 levels) and 25% on the 27GN950 (by up to 36),
   because that display shows colors outside Display P3. An extended-range
   float surface does not clip.

#### What this changes

- **macOS:** present to a 16-bit float surface in extended Display P3 and
  let the system convert. The canvas converts from the working space to
  Display P3 only. Moving between displays then needs no work.
- **Windows and Linux:** the render crate's curve, matrix, curve step, with
  the display's profile read per platform. Investigation 1's child surface
  must come first.
- **Engine:** the display transform is a light step with a cache key of the
  working profile, the target, and the engine's version. Decide whether one
  engine's handling of black is used everywhere, including on macOS.
- **Requirement on the GPU:** linear filtering of 32-bit float textures, or
  a fallback that reads the curves without filtering and interpolates in
  the shader.
- **Web:** a WebGPU canvas can be set to sRGB or Display P3, 8-bit or float,
  and the browser converts. A page cannot read the display's profile, so
  the second route is closed to it.

#### Not done yet

- **A measurement of the screen.** Every result here compares numbers before
  the display. Confirming the light needs a colorimeter, or a person
  comparing against a color-managed reference.
- Windows and Linux.
- HDR. The surface is set up for it, and investigation 10 covers the rest.
- Values above 1 on the extended surface. The shader still clamps to the
  0 to 1 range, so the extended surface is set up but not yet used for
  colors outside Display P3 or for highlights.
- The 10-bit format, soft proofing, and a display profile built on a lookup
  table.
- The window moved between the two kinds of display while showing a known
  image.

### Color management: what is known (2026-11-24)

Read from source, not yet tested. This is the starting point for
investigation 9.

- **GPUI does not manage color for an application.** On macOS its renderer
  can set its own layer to Display P3, as an option, and otherwise leaves
  the default. Its Windows and Linux renderers set no color space. Images that GPUI draws are 8-bit and carry no profile.
- **The canvas has its own surface, and that is what makes color management
  possible.** In the spike wgpu owns the canvas layer, separate from GPUI's.
  A hook that drew the canvas into GPUI's own target would take GPUI's color
  space and 8-bit depth, so a separate surface is the better design for an
  image editor and not only a way around a missing hook.
- **wgpu 30 can set a color space on a surface:** sRGB, Display P3, extended
  sRGB (linear or encoded), extended Display P3, and BT.2100 PQ and HLG,
  where the platform supports them. On macOS the system then converts from
  that space to the display's profile.
- **The spike's canvas today** is 8-bit and uses the layer's default, which
  macOS treats as sRGB. It is color matched, but limited to sRGB.
- **Windows and Linux are the open part.** A surface color space there covers
  the standard spaces at most, and whether the system converts to the
  display's ICC profile depends on the system's settings. The portable way
  is for the render crate to do the conversion itself as its last light
  step: build a 3D lookup table from the display's ICC profile and apply it
  in the shader. That needs the profile of the display the window is on,
  read through each platform's own API, and a new table when the window
  moves to another display.
- **A browser** lets a WebGPU canvas declare sRGB or Display P3 and converts
  to the display itself. A page cannot read the display's profile or supply
  its own transform, so soft proofing and a custom rendering intent would
  have to be computed without knowing the display.

## Building blocks: what Seiza needs first (2026-11-24)

The owner's direction: build the editor's core from primitives in Seiza
first. A mono chain and a one-shot-color (OSC) chain each run as steps, then
go through masked editing and layer recombination. The OSC chain is now
built as a split of the color stack into channel stacks before the
document; see [one-shot-color processing](osc-processing.md). This section lists what
is missing and the order to build it. It was written after reading Seiza at
release 0.56.0.

### What Seiza has

- **Linear steps:** stacking, with demosaicing for OSC; background
  extraction; deconvolution; color calibration from Gaia; continuum
  subtraction; learned noise and sharpening models, which already tile.
- **Linear to display:** `seiza-stretch`, which analyses, resolves and then
  applies, and keeps an ordered `StretchStack`.
- **Composition:** RGB, LRGB, SHO, HOO, Foraxx, star stretch and screen
  recombination, each as a fixed function.
- **A plan:** Seiza's `docs/design/editing-tools.md` proposes a `seiza-edit`
  crate with domain tags, masks, recipes, curves, saturation and multiscale
  tools. None of it is built.

### What is missing

1. **A step that runs on a region.** Every step takes a whole image.
   [Investigation 3](#3-crop-preview-loop-2026-11-24) measured the cost:
   deconvolution takes its noise floor from the pixels it is given, so a
   crop differs from the whole image by 13% of the step's change. A step
   must resolve a plan once from the whole image and then apply that plan to
   any region, with a stated padding. Crop previews, tiled mosaics and cache
   keys all depend on this.
2. **More than one or three channels.** Seiza's steps take a mono image or
   interleaved RGB. Mono work needs any number of named bands. OSC needs RGB
   that can later split into bands. The split is built:
   `seiza_compose::split_rgb` and `unmix_lines`, as
   [one-shot-color processing](osc-processing.md) describes.
3. **A tag for linear or display-referred samples** on every image a step
   takes, and a refusal when a step is given the wrong one.
4. **Masks:** one shared type, its sources (a luminance range, a star layer,
   painted strokes) and ways to combine them.
5. **Layer recombination:** blend modes, opacity and masked blends as
   general operations. They exist today only inside functions such as the
   star screen.
6. **A record of steps** of mixed kinds, each with its resolved plan.
   `StretchStack` covers stretches only.
7. **One definition for each light step, in two forms.** The canvas runs
   stretch, curves, blends and masks as shaders. Each needs a CPU form and a
   shader form in Seiza, held together by a test, or the preview and the
   export differ.
8. **Display adjustments:** curves, saturation and SCNR, planned for
   `seiza-edit`.
9. **Color-managed and HDR output:** ICC profiles and AVIF in
   `seiza-image-io`.

### Order of work

Each item is built in PSF Guard first unless it says otherwise.

1. Keep Seiza's editing-tools design record in step with the findings
   above when the first piece moves there: region application with
   whole-image statistics, any number of bands, and the two-form rule for
   light steps.
2. **Foundations** (built, in `image_steps`): `Region`, the sample domain and its refusal, `Mask`, and
   the contract for applying a step to a region, with a check that every
   step must pass: a region's result equals the same pixels of the
   whole-image result. No new image algorithm.
3. **Deconvolution on the contract.** It is the step with the measured
   defect, and the check from step 2 is its test. This one needs a change
   inside `seiza-deconvolution`: the caller supplies the sample range, and
   the flux scale, which comes from the finished whole-image result and
   which a crop cannot know, is replaced or dropped. Then background and
   stretch, which already separate fitting from applying, then color
   calibration, continuum subtraction and the learned models.
4. **The step record,** shaped by the plans of the steps converted in step 3.
5. **Masks and blends,** CPU and shader together: luminance and star masks,
   painted strokes, blend modes, linear and screen recombination.
6. **Band records** in color composition, in place of the fixed roles.
7. **Light display steps:** SCNR, curves and saturation.
8. Later: tiled storage for mosaics, the multiscale tools, color-managed and
   AVIF export.

After step 3, a mono chain and an OSC chain run on a region and their
previews match the committed result. After step 5, masked editing and layer
recombination work. PSF Guard's engine crate and Studio build on those.

### Where the work happens

The owner's direction (2026-11-25): add no new Seiza crate now, and iterate
on larger additions in the PSF Guard repository first. A piece moves to Seiza
once its shape has settled against real steps.

- **The foundations** are the `image_steps` module in PSF Guard's main
  crate: `ImageShape`, `Region`, `Domain`, `Mask`, and the `RegionOperation`
  contract with `region_mismatch`, the check that a region's result matches
  the whole image's. They add no image type; a step takes a slice with its
  shape, as Seiza's steps do.
- **A Seiza step is wrapped here** in a `RegionOperation` and tested with
  `region_mismatch` before its crop preview is relied on. Where a step
  cannot keep the contract from outside, as with deconvolution's noise
  floor, the change to that step is a small PR to its existing Seiza crate,
  following the usual Seiza workflow.
- **A first version was opened as a new Seiza crate** (theatrus/seiza#504)
  and withdrawn on that direction. Its branch, `image-foundations`, remains
  as the starting point for the later move, together with the amendment it
  made to Seiza's `docs/design/editing-tools.md`.

A review of that first version changed the design, and the changes are in
the module: region arithmetic cannot overflow, a masked blend is exact where
the mask is 0 or 1, and a block carries the whole image's shape so a step
can tell which of its sides are image edges.

## Staged workflow and the scaffolding (2026-11-25)

The owner's direction: Studio is a staged workflow, with different panes for
each stage. Manual edits, the heal brush and masking are possible at
different steps. At each junction between stages a person can instead open
the intermediate image in an external editor, such as Photoshop, correct it
there, and continue from the corrected file. Memory use, work on the
viewport, and efficient previews of very large images shape the design from
the start.

The scaffolding is the `studio` module in PSF Guard's main crate. It has no
window and no GPU code. The canvas and the GPUI panes will call it.

### Stages

A document has six stages in a fixed order. Each stage holds an ordered list
of steps and ends at a junction.

| Stage | Works on | Typical steps | Panes |
|---|---|---|---|
| Sources | linear | choose stacks or masters, name bands, register, crop | source list with band records; coverage and registration check |
| Linear | linear | background, deconvolution, noise reduction, star separation, color calibration | step list; canvas with a temporary display stretch; full-resolution crop preview; measurements |
| Stretch | linear to display | one stretch per band or layer | histogram with the transfer curve; before and after |
| Combine | display | layers, each with its own color, mask, adjustments and blend; palettes; star recombination | layer list; the selected layer's adjustments and mask; band color assignment |
| Finish | display | adjustments to the combined image as a whole: curves, saturation, local contrast, retouching | adjustment list; mask list; before and after |
| Export | display | color space, standard and HDR renditions, file format | rendition previews side by side; file settings |

A mono document has one chain per band through Sources, Linear and Stretch,
and the bands meet in Combine. An OSC document was planned with one RGB
chain through those stages, which may split into bands by dual-band
extraction in Linear. It is built otherwise: a color stack is split into
channel stacks before the document is made, as red, green and blue or as
the lines of a dual-band filter, so an OSC document has one chain per
channel like a mono one.
[One-shot-color processing](osc-processing.md) gives the reasons and the
modes.

Combine and Finish divide the work after stretching:

- **Combine is per layer.** Each layer has a source, a color, a blend mode,
  an opacity, a mask, and its own list of adjustments. Editing that is
  specific to one band, to the stars, or to one region of one layer happens
  here. A layer's source is a band's stretched result or the result of any
  earlier step, either following that step or frozen as it was.
- **Finish is global.** Its steps act on the combined image, every layer at
  once. A Finish step may still carry a mask, so "global" means across
  layers, not necessarily across the whole frame.

A step refuses a stage whose samples it does not work on. Deconvolution is
refused in Finish, and curves are refused in Linear.

### Manual edits

Painting a mask and healing are steps like any other, and are allowed in
every stage from Linear to Finish. Each is stored as strokes in document
coordinates, never as pixels, so the edit is small, can be undone, and is
drawn again at any zoom.

- **A painted mask** limits the step it is attached to. Strokes add to it or
  subtract from it, in order. Since 2026-11-28 a stroke has an opacity
  (the mask brush's **Opacity**): an adding stroke raises the mask to that
  level and lowers it nowhere, and a subtracting stroke lowers it to 1
  less that level, each once along the stroke's whole length (Seiza's
  `SegmentBlend::Raise` and `Lower`). A stroke saved before, and a heal's
  stroke, has none and is drawn as it always was.
- **The heal brush** copies from a nearby source area into the stroke and
  matches the brightness around the two areas, so the patch does not show as
  a step in the background. The difference is measured once, when the
  stroke is made, and stored with the stroke: since 2026-11-28 as a surface
  along the stroke (see "Healing blemishes"), before that as one brightness.
  A crop and the whole image then heal alike.

### File layers and external editors (2026-11-29)

A picture edited in another app is a layer that shows an image file
(`LayerSource::File`). This replaces the junction, where an edited file
stood for the whole picture at the end of the Finish stage. As a layer the
edit can be hidden, masked, blended, adjusted and removed like any other,
and the layers beneath it stay as they are.

#### What a file layer is

- **Add › Layer › From a file…** adds a layer on top of every layer that
  shows a TIFF (8-bit, 16-bit or 32-bit float), PNG, FITS or XISF file.
  Studio reads the file with the readers it reads stacks and exports with
  (`seiza_image_io::open`); it has no decoder of its own.
- The file must be the size of the picture's whole frame, or of its crop.
  A file of the crop's size, as an export is, is placed at the crop's
  corner; the layer records that place (`origin`), so a crop changed later
  does not move it, and the rest of the frame is black in that layer. A
  file of any other size is refused with a message that gives the file's
  size, the picture's and the crop's.
- The picture keeps its own copy of the file in the folder beside its
  document (`Iris.json` has `Iris.files`), named by the SHA-256 of its
  content with the file's extension. The picture does not depend on where
  the file was.
- The layer follows its file. While the file the copy was made from is
  still there (`follows`), Studio reads that file's size and time about
  once a second. When they change, Studio copies the file again, hashes
  the copy, and records the new content in the layer; the copy of the
  content before is removed once no layer shows it. Recording a new save
  is Studio's change, not an edit for Undo to take back.
- **What the file's values mean.** They are read as display values in the
  working space, Rec. 2020 on the sRGB curve: 0 is black and 1 is SDR
  white. A 32-bit float file's values above 1 are brighter than white, for
  an HDR picture. An ICC profile in the file is not read, so a file in
  another space is drawn with the wrong colors. A TIFF Studio exported is
  in the working space and comes back exactly; a PNG Studio exported is in
  Display P3 and does not. One channel is drawn as gray.

#### How its pixels are drawn

The canvas and the CPU renderer draw a file layer as they draw what a
processing tool made. Studio reads the picture's copy on a thread of its
own into one plane per channel, each the size of the frame with its pyramid
of means (`DerivedKind::File { layer, channel }`). The canvas draws from a
tile source of the store's channels and those planes
(`DerivedSource`), and an export or a sample renders with the same planes
(`StoreSource::with_planes`). In the scene the layer is a group: its
channels over black in their primaries, then the group's end with the
layer's opacity, blend and masks, followed by the layer's own adjustments.
Until the file is read, the pane's label lists the layer as not drawn.

#### The round trip to an editor

**Open in external editor**, under Final picture and in each row's Export
section, does three things:

1. It exports the row's picture beside the document, as `Iris.edit.tif`.
   The file is the whole frame, without the crop. A file that is there is
   never written over: the next export is `Iris.edit-2.tif`.
2. It adds a file layer on top of every layer that shows the file.
3. It opens the file. Studio does not wait on the app.

Settings › External editor chooses the file's format and the app
(2026-12-05). The format is a 16-bit TIFF (the default), a TIFF of 32-bit
floats, an XISF or a FITS: each is a format a file layer reads, and each
holds the working space's values, so the layer shows the saved file as the
editor left it. PNG and JPEG are left out because they are written in a
display space. The app is the file's default app unless a person chooses
one: on macOS an application's `.app`, opened with `open -a`, and
elsewhere a program run with the file. Both are kept in `canvas.json`.

When the app saves the file, the layer shows the edit. Hiding or removing
the layer goes back to Studio's picture. **Open in external editor** on the
file layer opens its file again; when that file is gone, as on another
computer, Studio first writes the picture's copy beside the document and
the layer follows the new file.

The layers beneath a file layer can still change. The file does not follow
them: it holds the picture as it was exported. Export again to edit the
current picture.

#### Documents from before file layers

A document written before 2026-11-29 may hold an edited file at the Finish
stage's junction. `Document::from_json` makes it a file layer named
"Edited in another app" on top of every layer, with an id made from the
file's hash so the same document always gives the same layer, and sets the
junction back. A junction whose file was exported and never edited leaves
no layer: that file held Studio's own picture. The junction's record stays
in the document format so those documents load; nothing writes it any more.

Two faults of the junction flow go with it. The edited file was the crop,
and it was drawn from the frame's corner, so a cropped picture's edit came
back shifted by the crop's offset; the migrated layer is placed at the
crop's corner. And every pane drew the edited file, an input's pane
included; a file layer is drawn only where the layers are.

#### On a PSF Guard server

Each file a file layer shows is uploaded with the revision that uses it,
from the picture's own copy, as a revision file with the role `layer-file`,
its SHA-256 and its name. A file is stored once however many layers and
revisions use it, and a file exported for an editor is that same file.
Opening a revision on another computer downloads each file the picture's
folder lacks. A revision from before file layers names its file with the
role `edited`; it is fetched the same way.

### The workspace file (2026-11-29)

**Export workspace…**, under Final picture, writes a picture as one file
that opens on another computer with no server. **Import workspace…**, there
and on the start page, opens one as a new picture. The format is
`psf_studio_core::workspace`.

A workspace file has the extension `.psfstudio`. It is an uncompressed tar
archive: the large entries are FITS stacks and TIFFs that compress little,
and a tar is written and read in one pass with no entry held in memory.

| Entry | Kind in the manifest | What it is |
|---|---|---|
| `document.json` | `document` | The document. |
| `history.gz` | `history` | The document's history, when there is one. |
| `server.json` | `server-link` | The picture's link to its document on a server, when it has one. |
| `files/<sha256>.<ext>` | `layer-file` | A file a file layer shows, once per content. |
| `sources/sources.json` | `sources-list` | The list of the picture's stacks. |
| `sources/<job>-<group>.fits` | `stack` | One channel stack. |
| `sources/<job>-<group>-clipped.fits` | `clipping-map` | A stack's clipping map, when there is one. |
| `sources/<name>.json` | `source-record` | Another record of the sources folder, such as the first stack's plate solve. |
| `manifest.json` | | The manifest, as the last entry. |

The manifest gives the format's name (`psf-studio-workspace`), its version
(1), the picture's name, and each entry's path, kind, size in bytes and
SHA-256. It is last so each file is hashed as it is copied in.

A workspace does not hold what Studio computes: the tile store, the tools'
results and the list of where the stacks were on the exporting computer.
Stacks read in place there are copied into the workspace under the name a
sources folder gives a stack it holds itself.

An export writes to a temporary name beside the file and renames it into
place, so a stopped or failed export leaves no file. An import:

1. copies every entry to a temporary folder in the pictures folder,
   hashing each as it is written;
2. refuses the workspace, and removes the temporary folder, when an
   entry's path would leave the folder (an absolute path, `..`, a
   backslash or a drive), an entry is not a plain file, an entry's size or
   hash differs from the manifest, the manifest lists an entry that is
   missing, the workspace holds an entry the manifest does not list, or the
   format version is newer than this build reads;
3. moves the files into place under a name no picture has, the document
   last, and notes in the sources folder that the picture came from a
   workspace;
4. prepares the store from the stacks, as opening stack files does. A tool
   this computer lacks is left to run later, and the picture still opens.

The imported picture's file layers follow no file: each shows the copy the
workspace brought. A picture linked to a server keeps its link, so it can
be saved back to that server later, and opens without the server.

### Memory and very large images

Nothing in the scaffolding takes a whole image. Three rules:

1. **Everything reads by region.** A source, a cached result, an edited file
   and a chain of steps all answer the same request: the samples of one
   region. A step applied to a source is itself such a reader. It asks its
   source for the region grown by its padding, applies, and cuts the padding
   off. Stages stack this way, and no stage holds more than the block it is
   working on.
2. **Every read has a price before it runs.** A reader reports the peak
   bytes a region will need: the block, the result, and the step's working
   copies. Seiza's deconvolution holds about eight copies of its input.
3. **A read over budget is cut into tiles.** Each tile is read with its own
   padding and written into the result, so the whole equals an uncut read.
   If one tile of the smallest size still exceeds the budget, the read is
   refused with both numbers. Nothing falls back to loading the image.

### Work on the viewport

The canvas asks for what is on screen, at the pyramid level that matches the
zoom. A document chain is built for that level:

- A step that maps each pixel alone runs unchanged at any level.
- A step with a radius runs with the radius scaled to the level, so a blur
  looks the same at every zoom.
- A step whose result depends on pixel scale, such as deconvolution or noise
  reduction, is left out of a reduced view, and the view reports which steps
  it left out. Those steps are shown on a full-resolution crop, and their
  committed result is read from the cache once it exists.

At 1:1 the view is exact: the same steps and settings as the committed
result, applied to the visible region plus padding.

### What is built

In `crates/psf-studio-core/src/studio/`, with tests:

- the document, its stages and step records, saved as versioned JSON;
- region readers, steps as readers, the price of a read, tiling within a
  budget;
- chains for a pyramid level, with the list of steps a reduced view left
  out;
- strokes, painted masks and the heal brush;
- file layers, and the junction's record that documents from before them
  still load;
- the workspace file (`psf_studio_core::workspace`);
- the tile store, written from any region reader within the memory budget.

The document records layers, with their blend mode, opacity, color, mask and
steps. A layer's color is in the working space, Rec. 2020; document format
1 kept it in Display P3, and `Document::from_json` carries such a document's
colors over (`adopt_working_space_colors`). A red, green or blue input's
layer of its own pure primary takes Rec. 2020's, since calibration carries
those channels into Rec. 2020.

The spike's canvas draws from the document in three passes, all on the GPU:

1. **Masks.** Each masked step's strokes are drawn into their own layer of
   one mask texture, at the surface's size. A stroke being drawn goes into a
   last layer and shows as an overlay.
2. **Layers.** Each tile is drawn once into a float image the size of the
   surface. The shader goes through the Combine stage's layers bottom
   first: stretch the layer's band, apply the layer's own curve, color it,
   and blend it onto the result so far by the layer's mode and opacity.
3. **Finish.** One full-surface pass applies the Finish steps in order,
   each limited by its mask, then the stroke overlay and the display
   transform. A heal reads the combined image at its source pixel and
   applies the earlier steps there.

With eight layers and two Finish steps at 3840 × 2160 the three passes take
0.8 to 1.1 ms of GPU time on the M4 Max, against 0.4 to 0.6 ms for the
earlier single pass. One draw holds 24 layers, 8 Finish steps, 15 painted
masks, 8 computed masks and 16 heals. Since 2026-11-27 Seiza draws a
picture with more than that in batches: its Finish steps become steps on
top of the stack, and each batch of layers starts from the picture the
batch before it drew, so a group can span batches. Studio passes every
layer, mask and step to Seiza and leaves nothing out for the picture's
size. What the GPU cannot draw at all, such as a computed mask of more
than two inputs, is still listed as left out.

Not drawn yet: Linear-stage steps, which are heavy steps for the tile path;
a layer whose source is an earlier step's result; a heal whose source is
off the surface; and the brightness match of a heal, which needs the engine
to read the image.

A tile store keeps an image on disk with its pyramid, and is a region reader
like any other; see
[investigation 5](#5-tile-format-2026-11-25-first-result).

The spike's canvas draws from a store. The renderer takes a tile source,
which gives the document's size, pyramid levels and band count, and any
tile of any level; the synthetic document and a store on disk are two
sources. Opened on a 12,000 × 8,000, eight-band store of 4.1 GB, the canvas
read a tile from disk in 6.6 ms, against 14 ms to compute a synthetic one.
Through the whole measurement script it had no late frame, no blank tile,
and no tile from a coarser level while panning at 1500 or 6000 pixels per
second. After a jump to an unloaded area the view was sharp within 81 ms.
That run was on a 1293 × 970 surface at 120 Hz, not the 3840 × 2160 surface
of investigation 1, so it shows the store keeping up, not a 4K frame cost.

FITS and XISF frames are sources too, read by region through Seiza:
`studio_frames::FrameSource`. The `studio-store` command writes a store
from a frame.

Not built: any Seiza step wrapped as a Studio step, the round-trip file
writer and reader, and undo history.

## Seiza does the work; Studio starts from PSF Guard's flow (2026-11-25)

The owner's direction, which governs everything above:

- **Seiza has the core operations, and Studio uses them.** Reading FITS and
  XISF, stretching, background, deconvolution, color calibration,
  composition and star handling are Seiza's. Studio does not copy or
  rewrite them.
- **Where a Seiza API does not fit, the API is fixed in Seiza,** on a
  branch, in the crate that owns the operation, by making it more flexible.
  Studio does not work around it with its own version.
- **A new document is PSF Guard's processing flow.** It starts as the steps
  PSF Guard's previews already apply, with the same results. What Studio
  adds is that every step is interactive, and that the final composition is
  far more adjustable.

### Where this stands

| Part | Whose code runs | State |
|---|---|---|
| Reading a FITS or XISF frame by region | Seiza's windowed reader, through `image_io::read_window` | Built: `studio_frames::FrameSource`, and the `studio-store` command |
| Stretch on the canvas | Seiza's sample domain and automatic midtones stretch; the canvas samples the resolved curve into a table and draws from the table | Built in the spike. The shader holds no stretch math |
| A layer's Curves, and Saturation, on the canvas | The spike's own shader code | Stand-ins. Seiza's planned curves and saturation replace them, as tables or as shared shader source |
| Heal, painted masks, blends | New in `studio`; Seiza has none | Candidates to move to Seiza once settled |
| Tile store and pyramid | New in `studio`; Seiza has no tiled store | PSF Guard's cache format, like its other caches |
| `image_steps` types | New here; drafted for Seiza and withdrawn | Moves to Seiza once settled |
| Display transform | Little CMS in the spike; Seiza has no color management | To decide: a Seiza crate, or PSF Guard's |
| Linear steps | None runs yet | Seiza's, wrapped as steps |
| The default document | The mapping in `studio::flow`, from a Color processing setup's settings | Built: see “The default document” |

### The default document (2026-11-25)

A new document is made from a Color processing setup, the settings PSF
Guard's color previews already use (`StackColorProcessing`).
`studio::document_from_color_setup` turns the settings into steps, and
`studio::color_setup_from_document` turns the steps back into settings.

| Setting | Stage | Step |
|---|---|---|
| A channel of the color card | Sources | Channel stack, one per channel |
| `background_extraction` | Linear | Background extraction |
| `input_processing` | Linear | Inputs follow their channel cards |
| `input_deconvolutions` | Linear | Deconvolution, one per channel |
| `input_rc_astro` | Linear | One tool step per tool of each channel's chain: Sharpening, Noise reduction, Star removal |
| `emission` | Linear | Subtract continuum |
| `color_rc_astro` | Linear | One tool step per tool, with the band of the color group it runs on (`rgb`, or `lines` without red, green and blue) |
| `color_calibration` | Linear | Color calibration |
| `input_stretches` | Stretch | Stretch, one per channel per stretch, in order |
| `narrowband` | Stretch | Narrowband balance and stars |
| `output_stretches` | Finish | Output stretch, in order |
| A channel of the color card | Combine | One layer per channel |

The rules the mapping keeps:

- **A step stores PSF Guard's settings unchanged.** The step's settings are
  the JSON PSF Guard saved. The settings read back from the document are
  equal to the settings it was made from, so the existing pipeline gives the
  same image and uses the same cache entries. Tests check this for the
  built-in default setup, in JSON and through `StackColorProcessing`.
- **A step that is off is left out of the settings,** which is how PSF Guard
  records a tool that is off.
- **A step Studio adds stays out of PSF Guard's settings.** A heal stroke or
  a Finish curve has no place there.
- **A setting this build does not know is kept,** in a step in the Export
  stage, and written back. A document opened and saved by an older Studio
  does not drop a newer PSF Guard's settings.
- **A channel the setup did not save takes the stretch the saved channels
  share,** when they all share one. NII gets the default stretch this way.
  A channel the setup saved and the card lacks keeps its stretch.
- **The order of steps does not depend on the order of keys in the file.**
  Channels sort by name. The spike caught this: its `serde_json` keeps key
  order and PSF Guard's sorts keys, and the two gave different step orders.

`studio_flow` is the typed side: it takes a `ProcessingSetupRecord` or a
`StackColorProcessing` and refuses a View setup and settings the color
pipeline would refuse. The spike's new document is this flow over the
default setup, with a Curves and a Saturation step added in Finish so that
stage has something to draw.

What this does not do yet:

- **Only the first steps run.** See “Studio runs the flow; PSF Guard
  shares the steps.” The canvas still draws only the stretch, the layers
  and the Finish stand-ins.
- **The order inside a stage is the pipeline's phase order, not a second
  source of truth.** The color pipeline runs its phases in a fixed order.
  Moving a step in Studio does not yet change what the pipeline does.
- **Narrowband is one step.** Its settings cover the palette, the balance,
  star separation and green reduction. Combine needs these as separate
  layers and mixes; see “Combine: what layering has to support.”
- **The layer colors are the spike's,** not the palette in the settings.
- **The spike's Add buttons make steps with no settings.** A Deconvolution
  step added that way has no channel, and reading the settings back refuses
  the document until the step has one.
- **Not tested against a setup a person saved.** This Mac has no
  `processing-setups.json`; the tests use the built-in default and settings
  written for the tests.

### Studio runs the flow; PSF Guard shares the steps (2026-11-25)

Two directions from the owner settle how the flow runs:

- **Studio does all the color processing. It starts from PSF Guard's
  channel stacks.** PSF Guard stacks each channel; Studio fetches the
  stacks and does everything after. A first version sent the document's
  settings to the server as a color preview request and downloaded the
  result. That was dropped: it left Studio showing a finished picture with
  nothing to adjust.
- **The steps are one piece of code that PSF Guard's color previews also
  call.** A step holds the order of the Seiza calls and the rules around
  them, and knows nothing of jobs, caches or progress bars. The caller
  passes a function that hears what the step is doing and may stop it.
  For now only Studio gives interactive feedback; PSF Guard runs the same
  steps inside its jobs.

- **The existing PSF Guard flow does not change.** A routine is
  generalized so Studio can call it interactively; what PSF Guard's color
  previews do with it stays the same: the same results, progress lines and
  cache keys. Each move is checked with the existing tests and against a
  job PSF Guard recorded before the move.
- **Later, PSF Guard renders a Studio document with the same engine,**
  with no interface: the document's steps run headless in a job, so what a
  person adjusted in Studio can be reprocessed when the stacks change.

What is built:

| Piece | Where | State |
|---|---|---|
| List and download a target's channel stacks | `studio_sources::Server` | Built. One current stack per channel; a channel with several is refused until a person can choose |
| Background step: fit each channel in its own frame, choose one model for all, refit, correct | `color_steps::correct_channel_backgrounds` | Built, and `compose_color` now calls it. PSF Guard's progress lines, stop check and recorded fits come from the events |
| Register channels and place them on the reference grid | `color_steps::register_channels`, `place_on_reference` | Built, and `compose_color` calls `register_channels`. Its progress lines, stop check, log line and recorded transforms come from the events. `compose_color` still resamples with its own call |
| Prepare a document's channels | `studio_sources::RegisteredChannels::prepare` | Calls the shared steps in PSF Guard's order |
| The channels as one linear image, read by region | `RegisteredChannels` as a `RegionReader` | Built. Channels stay as planes and a region is interleaved when read |
| `studio-sources` command | `commands::studio_sources` | Fetches, prepares, writes a tile store and the document |

The document decides what runs: `studio-sources` reads the background
settings from the document's Background extraction step, and a step turned
off does not run.

Checked on real data, 45 local Sh2-157 frames (15 each of R, G and B),
stacked by a test server on a scratch copy of the database:

- Registration gave the numbers the server's own color job logged: green
  0.054 px RMS over 1766 stars, blue 0.080 px over 1656.
- The three background fits are equal, field for field, to the fits the
  server's color job recorded: model, coefficients, reference level and
  every sample.
- The whole run took 1.5 s and peaked at 574 MB for a 6248 × 4176 image
  of three channels.
- The store opens on the canvas with the default flow: stars are white and
  the background is neutral.

#### Live background strength

A person moves the strength of Background extraction and the canvas
follows at once, with no refit:

- Preparation keeps two planes per channel on the reference grid: the
  channel before the step, and corrected in full. The tile store names the
  corrected plane after the step, such as `red@step-<id>` (see “Each tool
  is a step”).
- Seiza's correction changes each sample in proportion to the strength,
  in Subtract and in Divide, and resampling keeps proportions. So the
  channel at any strength is a blend of its two planes. A test compares
  the blend with correcting at that strength and placing the result:
  they agree to 2e-6 on samples near 0.2.
- The canvas blends the two planes in the layer shader, before the
  stretch. The slider writes `strength` into the step's settings, which
  are PSF Guard's, so the document still reads back as a setup.
- The stretch is analysed again from the blended samples when the
  strength changes, because the stretch is applied to corrected data.

On the Sh2-157 stacks the gradient is plain at strength 0, weaker at 0.5
and gone at 1. Moving the slider reached the GPU in about 1 ms. The store
is twice the size, 6 channels for 3, and preparation peaked at 811 MB.

The cost is memory and disk, and it covers one setting. A step whose
result is not in proportion to its setting cannot be made live this way.

#### What the view shows, and how a person picks it (2026-11-25)

This part is written so the interface can move to another toolkit, a web
canvas included, without being designed again. The rules live in
`studio::view`, which knows of no toolkit and no GPU; the GPUI panes only
draw buttons and hand the result to the canvas.

A person picks three things. Each is a row of buttons under the stages,
and a sentence under them says what is on screen, such as “green on its
own, after the Linear stage, drawn with the view stretch, not saved,
because the view stops before the stretch.”

| Choice | Options | What it means |
|---|---|---|
| Show | One tab per channel, and Combined | A channel is drawn on its own, in gray. Combined blends the layers as the Combine stage does |
| Up to | Start of stage, Selected step, End of stage, Final | The last step the view applies. This is how a person sees an intermediate result. Changing stage moves it to the end of that stage |
| Stretch | Document's, Preview | The document's stretch is each channel's own Stretch steps. The view stretch is for looking only and is never saved or exported. A channel the view has not stretched yet is drawn with the view stretch, and the sentence says so. A channel with no Stretch step that is on, under an Output stretch the view draws, is drawn linear: the Output stretch stretches it (`PlannedStretch::Linear`) |

`studio::plan(document, view)` returns what a canvas draws: for each
channel the background step that applies and the stretch to use, whether
the layers are blended, which Finish steps apply, and the sentence. A
channel view applies no Finish step, because those act on the combined
image.

Channels are not assumed to share settings:

- **A step with a channel applies to that channel. A step without one
  applies to every channel that has no step of its own of that kind.**
- **A channel's own step decides for that channel, on or off.** Turning
  it off turns the step off for that channel; the channel does not fall
  back to the shared step.
- **Settings for**, with the channel's name, copies a shared step for the
  viewed channel, right after the shared one. The shared step's row then says
  “every channel, except this one: it has its own.”
- **Stretch is per channel from the start.** Each channel's slider writes
  that channel's own Stretch step.
- **The step list follows the view.** A channel tab lists that channel's
  steps and the shared ones; Combined lists all.
- **A channel's own Background step is Studio's.** PSF Guard's setup holds
  one background for every channel, so the settings read back from the
  document keep the shared step and leave the channel's own out.

Tried on the Sh2-157 stacks: green on its own in the Linear stage, given
its own Background step and moved to strength 0. The combined view then
showed green's gradient with red and blue still corrected.

What the canvas needs from a toolkit, for whoever ports it:

1. A surface the canvas renders into, behind the interface, with pointer
   events reaching the interface first.
2. Per frame: the view transform, a list of layers (tile channel, color,
   opacity, blend mode, curve, an optional second tile channel with a
   blend amount), one stretch table per layer, the Finish steps and the
   mask strokes. `Frame` in the spike's render crate is that list.
3. Tiles as array textures with one layer per stored channel, fetched by
   level and position.

Everything above the frame is `studio::plan` and the document, which are
plain Rust and compile to WebAssembly.

Not done in the view:

- **A step's result in the middle of a channel's chain** is shown only for
  the steps the canvas can apply: the background strength, the stretch
  and the Finish steps. Other steps are recorded and not drawn.
- **The view stretch** is set with **View stretch** in the top bar, which
  opens a panel under the button: any of Seiza's stretches but the layered
  ones, Automatic midtones to start. Studio keeps it while it runs; the document does not, and an
  export leaves a channel nothing stretches linear. It is used only where
  nothing stretches a channel, never in place of a document's stretch. It
  cannot be linked across channels.
- **Brushes are offered in the Finish stage only,** where the canvas draws
  masks and heals. They were shown in every stage and did nothing there.
- **A channel's own Background step changes its strength only.** The fit
  is still made with the shared settings.

#### PSF Guard's flow after the moves

The existing flow must not change. After both moves, a color preview
built fresh by the refactored server gave the same registration
transforms and the same background fits, field for field, as the job the
server recorded before any code moved. The 159 color and Studio tests
pass.

The order to move the rest of `compose_color` into `color_steps`, each
with the same check against a recorded job: resampling; deconvolution and RC-Astro tools on the channels; continuum subtraction;
color calibration; stretch; narrowband balance and stars; composition;
output stretch. `color_steps` still takes its settings types from
`server::stack_preview::color`; they move with the steps.

Not done:

- **Catalog protection.** PSF Guard keeps solved catalog emission out of
  the background samples. Studio reads no plate solve yet, so it protects
  nothing. The test stacks had no solve, so the fits still matched.
- **Interactive background beyond strength.** The strength is live; see
  “Live background strength.” A change to the model, the samples or the
  mode still reruns the preparation, which takes 0.3 s for these frames.
  Correcting only the tiles in view needs theatrus/seiza#509, which is
  open and not used here yet. It applies when the fit and the view share a
  grid: the reference channel, a one-shot color image, a mosaic.
- **Memory for a mosaic.** Every stack is held while the channels are
  prepared. Seiza registers and resamples whole images.

#### Background methods: gradient correction

Gradient correction is the Background extraction step, not a step beside
it. Both model the sky's background and subtract it while keeping its
level, and a second step would leave two that do one thing under two
names, each with its own protected regions, strength and place in the
order. The step has a **Method** instead:

- **Surface** is the fit PSF Guard has always made: a plane or a gentle
  curve through sample windows, chosen by held-out error.
- **Multiscale** is Seiza's `ModelConfig::Multiscale`: the background from
  the whole frame down to a scale, with stars and objects smaller than the
  scale left out. It follows a glow from one corner, which no low
  polynomial does. With a **reference image**, the model is of what the
  input has and the reference has not: see
  [A reference image](#a-reference-image).
- **GraXpert** is GraXpert's AI background model, run by GraXpert's own
  program: see [GraXpert as a method](#graxpert-as-a-method).

Surface and Multiscale are which model the step's `config.model` holds, so
nothing else about the step changes with either:

- The settings are PSF Guard's `StackBackgroundExtraction`, and
  `background_method` in the shared crate reads and writes them for
  Studio's controls. PSF Guard's color processing offers the same model
  under **Surface model**.
- The regions drawn with Protect are kept out of the cells the multiscale
  model measures, as they are kept out of the surface's samples.
- The fit is a `BackgroundFit` like any other: `backgrounds.json` records
  it, the store keeps the input before and after it, the canvas applies
  the strength, and an export renders the same planes.
- The step is part of an input's program (`changes_input`), and the
  program lists its settings, so the store's key changes with the method
  and with each of its settings. The model is in `seiza-background`, whose
  version the pinned Seiza gives.
- Changing the method or a setting is an edit of the step's settings: it
  is undone and saved like any other, and runs when the tools run.

The inspector shows three sliders for Multiscale, with Seiza's ranges:
Scale (1/64 to 1/2 of the frame's longer side, 1/8 to start), Smoothness (0
to 1, 0.5) and Object protection (0 to 1, 1).

GraXpert and a reference image are two keys beside PSF Guard's settings in
the step, `tool` and `reference` (`background_method::TOOL_KEY` and
`REFERENCE_KEY`). PSF Guard's `StackBackgroundExtraction` reads past both,
so its type, its validation and the identity of every color preview are as
they were. The step's program lists the whole settings, so the store's key
changes with either.

Not done:

- **The stretch on the canvas** is still the spike's Auto-MTF at its own
  target, not the stretch in the document's steps.

#### GraXpert as a method

GraXpert (2026-11-29) is both a method of the Background extraction step
and a provider of the processing tools. The two are one thing seen from
two sides:

- **A provider**, because GraXpert is an external program, like RC-Astro's
  tools. `tools::steps` has a fourth category, **Background extraction**,
  which a chain runs first, with one provider, `graxpert`
  (`Engine::GraXpert`). Everything the tools already do then applies with
  no second mechanism: `LocalHost` and PSF Guard's workers find it, list
  it and say why it cannot run; a result is kept under
  `stack-previews/rc-astro/<id>`, by the image, GraXpert's version, its
  background model's version and the step's settings; a worker task
  carries it (`remote_work::graxpert`); and **Settings › Processing ›
  Processing tools** lists it.
- **A method**, because in a document the Background extraction step
  already has a strength, protected regions, a place in the order, and the
  input before and after it in the store. A separate tool step would be a
  second step that does the same thing under another name. So the step's
  method names the provider: its settings hold `tool: {"provider":
  "graxpert", "parameters": {...}}`, which is one step of a tool chain.
  When the store is prepared, each input the step is for runs through
  that one-step chain, in its own frame, and the result is the input
  corrected in full. The canvas blends it by the step's strength as it
  does a fit.

What follows from that:

- **Settings.** **Smoothing** (0 to 1, GraXpert's default 0) and
  **Correction** (Subtraction, or Division), which the schema lists as the
  parameters `smoothing` and `division`. PSF Guard's chain controls draw
  them from the schema: a number field and the checkbox **Correct by
  division**.
- **The exchange.** GraXpert rescales whatever it reads so its lowest
  sample is 0 and its highest 1, and clips its corrected image to that
  range. `tools::graxpert` therefore sends the input on that scale
  already, as a 32-bit FITS file, asks for the background model (`-bg`),
  and reads only the model back. It carries the model to the input's own
  scale and applies GraXpert's own rule there: subtract the model and add
  its mean, or multiply by the mean over the model. No sample of the input
  is clipped or rounded on the way. The run is `GraXpert -cli -cmd
  background-extraction <file> -output <name> -correction Subtraction
  -smoothing <0 to 1> -ai_version <version> -bg`; `-gpu` is left to
  GraXpert's own preference.
- **No download.** GraXpert downloads its background model from its own
  server the first time it needs one. PSF Guard and PSF Studio never start
  that: the provider is offered only when a model is in GraXpert's data
  folder (`bge-ai-models/<version>/model.onnx`), and a run asks for that
  version with `-ai_version`. Without one, the provider's reason says to
  run a background extraction in GraXpert once.
- **Finding it.** `PSF_GUARD_GRAXPERT` (a path, or `off`), then `PATH`,
  then the installers' own folders (`tools::graxpert::standard_installs`).
  A CLI worker also takes `--graxpert` and the `graxpert` key of its
  settings file.
- **Without tools.** A preparation with no tools leaves the step out, as
  it does a tool step, and the record beside the store does not list it,
  so Studio shows it as still to run. A picture whose GraXpert step this
  computer cannot run still opens.
- **Protected regions** do not apply: GraXpert's model takes no mask. The
  fit is not recorded in `backgrounds.json`; the step's two planes are.
- **In PSF Guard**, GraXpert is the **Background extraction** choice in a
  stack's processing tools and in each color input's. It is not offered
  for the color channels together. A document's GraXpert step converts to
  that chain step and back (`studio::tool_step`,
  `color_setup_from_document`).

Not built: a field for GraXpert's path in either program's Settings (the
environment variable and the worker's option are the way, as for
rc-astro), a button that has GraXpert download its model, GraXpert's
denoising and deconvolution, and its RBF, spline and kriging methods,
which need sample points.

#### A reference image

A Background extraction step with the Multiscale method can take a
reference image (2026-11-29): another picture of the same sky that does
not have the picture's gradient, such as a wider field or a survey image.
Seiza's `fit_background_against_reference` then models what the input has
and the reference has not, so an object of any size stays, and the scale
can be much smaller.

- **The file.** A person chooses a FITS, XISF or TIFF file. Studio copies
  it into the picture's files folder under the name its content gives it,
  as a file layer's file is kept, and the step's settings record it as a
  `LayerFile` under `reference`. `Document::kept_files` lists it with the
  layers' files, so a workspace file and a picture saved to a server
  carry it.
- **Its plate solution** is the one in the file's header, when it has
  one. Otherwise Studio plate solves the copy from its stars when the file
  is chosen (`background_reference::solve`) and keeps the solve in the
  step's settings, under `reference.solution`, as a kept solve. The
  solution is then part of the document: undo, a workspace file and a
  server carry it with the file, and running the tools solves nothing. A
  file that has no solution and cannot be solved is refused when it is
  chosen, with the solver's reason, and leaves no copy.
- **The picture's plate solution** is the kept solve of its first stack,
  carried through the stack's layout, as color calibration reads it.
  Studio now also makes that solve when a step has a reference, where
  before it made it only for color calibration.
- **Placing.** `background_reference::place` resamples the reference onto
  the picture's grid with `seiza_stacking::reproject`, antialiased, with
  the pixels the reference does not cover left empty.
- **Fitting.** The fit is on the picture's grid, so an input still in its
  own frame is registered onto the grid first and stays there for the
  steps that follow. Both images are measured only on the pixels both
  have. The correction and its record are a `BackgroundFit` like any
  other, with the factor between the two brightness scales in
  `diagnostics.reference_scale`.
- **Which channel.** A mono reference is used for every input. Of a color
  reference, red, green and blue are each fitted against the channel of
  the same name, and every other input (luminance or a narrowband line)
  against the mean of the three (`ReferenceOnGrid::plane`). The fit finds
  the brightness factor itself, so the reference need not be taken
  through the input's filter.
- **Where the reference does not cover the picture**, Seiza leaves those
  cells out and continues the model from the nearest cells it measured,
  so a gradient there is corrected less well. A reference that covers
  none of the picture is refused.
- **What the reference must be**: the same sky, linear, and without a
  gradient of its own, because a gradient in the reference is added to
  the picture. Studio cannot check the last two, and the help text says
  so.

Not built: fetching a survey image, which waits on a decision about the
survey; a reference in PSF Guard's color previews, which have no way to
give the server a file; a reference for a mosaic, whose canvas has no
solve yet; and following the chosen file when it changes, as a file layer
does.

### Seiza changes this work has found so far

Each is a change to an existing crate.

1. `seiza-deconvolution`: take the sample range from the caller, and
   replace or drop the flux scale that needs the finished whole-image
   result, so a crop and a tile match the whole image.
2. `seiza-stretch`: give a resolved stretch as a sampled table, and map one
   value through a resolved sample domain. The spike gets both by calling
   `apply` on a ramp of values, which works and allocates for every table.
3. `seiza-stretch`: a stretch linked across the channels of a color image,
   resolved once and given per channel. The spike stretches each band on
   its own.
4. `seiza-background`: correct one rectangle of a fitted image, with the
   values the whole-image correction gives. Open as theatrus/seiza#509,
   reviewed, with the C export and the Python method; PSF Guard does not
   depend on it yet.

A real frame was the test: one 6248 × 4176 H-alpha sub of Sh2-157, read by
`FrameSource`, written to a store in 0.2 s, and shown on the canvas with
Seiza's stretch.

## Combine: what layering has to support (2026-11-25, for later)

The owner's direction for the Combine stage, recorded so the scaffolding
grows toward it. Nothing here is built. The spike's Combine is the simple
start: one layer per band, a fixed color each, six blend modes.

### What is wanted

- **Layers that compose as in Photoshop:** a stack with groups, where each
  layer has a mask, an opacity, a blend mode and its own adjustments.
- **Our own blend and mix modes** beside the general ones: the narrowband
  palettes, continuum subtraction, and luminance added to RGB by a variable
  amount, as in LRGB.
- **PSF Guard's star composition and Gaia correction passes** as part of the
  stack: a starless image and a stars image stretched separately and
  recombined, and star colors corrected from the catalog.
- **A stretch of its own for each layer.**
- **One band used more than once:** NII or He II as two layers, each mapped
  differently.
- **Bands mapped to color by rule:** Sloan filters by wavelength, as well as
  a color chosen by hand.
- **Masks on a layer,** for the imaging modes that need them.
- **Palettes that depend on the pixels,** as Foraxx does: the share of each
  band in a color changes with the bands' own values.

### Inspecting layers and adjusting them in place (asked for 2026-11-25)

In the Combine view a person must be able to:

- **Inspect a layer:** see it alone, see it with the layers under it, and
  see its mask.
- **Edit a layer:** its color mapping, opacity, blend mode, stretch and
  mask, as now, with the result on the canvas at once.
- **Add an adjustment layer at any place in the stack:** exposure,
  clarity, curves, saturation and the like. It changes what is under it
  and carries its own mask, painted or computed, so an adjustment applies
  to one region.

In the model an adjustment layer is a layer with no pixels of its own: an
operation, its settings, a mask, an opacity and a blend. The view model
gains a subject for one layer and for the stack up to a layer, beside one
channel and Combined. Finish steps become adjustment layers at the top of
the stack, so there is one way to adjust and not two.

**Tone curve** (2026-11-29) is an adjustment layer of this kind, modeled
on Lightroom's Tone Curve. Seiza's `seiza_compose::curve::ToneCurve` draws
it; the step's settings are the curve as Seiza serializes it (`shadows`,
`darks`, `lights`, `highlights`, `splits`, `points`, `channels`), read and
written by `crates/psf-studio-scene/src/tone_curve_step.rs`.

- **Regions:** Shadows, Darks, Lights and Highlights, each from -1 to 1,
  bend the curve within one part of the range, and three splits set where
  the parts meet (0.25, 0.5 and 0.75 at first). The curve meets the
  diagonal at each split, so a region changes nothing outside its part.
- **Point curve:** up to 16 points joined by a monotone curve, with no
  overshoot between points.
- **Order:** the regions apply first and the point curve to their result,
  on the canvas and in exports. The splits are then brightnesses the layer
  receives, where the editor's histogram shows them.
- **Applies to:** the luminance, with each pixel's color kept, or red,
  green and blue alike.
- **Above SDR white** the curve continues along its slope at white, at
  least 1, so an HDR picture's highlights keep their order.

The editor (`studio/app/src/controls/curve_editor.rs`) is a 256-pixel square: the
curve over a faint histogram, a vertical line at each split, and the
control points. A press takes the point under it or adds one on the curve
at that brightness; a drag moves it between the points beside it; a drag
well out of the square removes it. A press and its drag are one edit to
undo. A point is kept as the regions' value at its brightness and the
value it becomes, so the editor draws it where the regions give that
value (`ToneCurve::place_of`).

The histogram behind the curve is of the brightness the layer receives.
Studio samples the layer's result, not what it receives, so the editor
takes each bin of the result's histogram back through the curve at the
layer's opacity (`tone_curve_step::received_histogram`). That is exact for
the channel the curve maps while no mask limits the layer, and close
otherwise. Sampling the picture beneath the layer would replace it.

`Studio::add_curve_point_at_brightness` adds a point at a brightness the
layer receives, for the eyedropper; the control socket's `curve_pick`
calls it. The eyedropper's button is not wired to it yet.

**Color mixer** and **Color grading** (2026-11-28) are adjustment layers
of this kind, modeled on Lightroom's color panels. Seiza's
`seiza_compose::grade` does the work on the CPU and the GPU; Studio keeps
each control as one number in the step's settings, keyed by group and
name (`green_hue`, `shadows_saturation`, `blending`), in
`crates/psf-studio-scene/src/color_steps.rs`.

- **Color mixer:** Hue, Saturation and Luminance, each from -1 to 1, for
  red, orange, yellow, green, aqua, blue, purple and magenta. A color
  between two of them takes a smooth mix of both, so a gradient shows no
  edge. Hue at 1 turns a color to the next one in the list and at -1 to
  the one before; Luminance changes the light by up to one stop and leaves
  grays as they are.
- **Color grading:** Hue (0 to 360 on the color wheel), Saturation (0 to
  1, the tint's strength) and Luminance (-1 to 1, up to half a stop) for
  Shadows, Midtones, Highlights and Whole picture; **Blending** (0 to 1,
  how far the three tonal ranges overlap) and **Balance** (-1 to 1, where
  the shadows end and the highlights begin).

Both work in OKLCh, so a change of hue or saturation keeps a pixel's
brightness, which HSV does not. Above SDR white no control clips: a
change of color keeps a pixel's lightness, and a luminance change
multiplies its light. Each maps a pixel alone, so the canvas draws it in
the layer pass like Curves, and an export renders the same step on the
CPU.

**Multiscale HDR** and **HDR to SDR** (2026-11-29) are adjustment layers
that change the large-scale brightness of the picture and keep its fine
detail. Seiza's `seiza_compose::multiscale` does the work on the CPU and
the GPU as one operator; Studio keeps each control as one
number in the step's settings (`amount`, `starts_at`, `scale`, `detail`,
`into_headroom`, `protect_below`), in
`crates/psf-studio-scene/src/multiscale_step.rs`. Multiscale HDR's `mode`
setting chooses bright areas or, since 2026-12-10, dark structure; see
[Dark structure and the size of detail](#dark-structure-and-the-size-of-detail).

- **Multiscale HDR:** where the large-scale brightness is above **Starts
  at** (0 to 0.98, default 0.6), it moves by **Amount** (0 to 1, default
  0.5). **Into headroom** (0 to 1, default 0.5) chooses where the change
  goes: at 0 the bright areas are compressed beneath white, as PixInsight's
  HDRMultiscaleTransform compresses a core; at 1 they rise above white
  toward the picture's peak. A picture that is not HDR has no headroom, so
  the step compresses whatever Into headroom is, and the inspector shows a
  note that explains this.
- **HDR to SDR:** the large-scale brightness between **Starts at** (the
  knee, default 0.8) and the picture's peak is brought onto the range from
  the knee to white. Nothing beneath the layer is brighter than white
  after it, so it also brings back under white what Multiscale HDR or an
  HDR stretch lifted.
- **Scale** (4 to 256 picture pixels, default 64) is the size above which
  structure counts as large-scale. **Detail** (0 to 1; default 0.5 for
  Multiscale HDR and 0 for HDR to SDR) strengthens the detail where the
  brightness moved; at 0 the detail keeps the contrast it had.

**Starts at** is a brightness of the picture the layer receives, so it has
an eyedropper, and the control socket's `pick` takes `starts_at`. The
large-scale brightness is an edge-aware mean over two window sizes, so a
star's surroundings are not lifted into a halo. The windows are in picture
pixels: the canvas scales them by the zoom, so a view at any zoom and an
export show the same step. Zoomed in past the point where a window is
wider than 256 drawn pixels either side, the canvas draws the window at
256. Each such layer reads neighboring pixels, as a Tone and color layer
with local controls does: the canvas draws the layers beneath it first,
and one draw holds four such layers before the canvas draws in batches.

On the canvas the layer pass becomes a loop over pixel layers and
adjustment layers in order, each adjustment reading the image so far and
a mask layer. The spike's Finish pass already does this for curves,
saturation and heal with painted masks; it moves into the layer loop.
Clarity needs a blurred copy of the image so far, which is one more
target at a reduced size.

#### What is built of this (2026-11-25)

- **Model.** `LayerSource::Adjustment { operation, settings }` is a layer
  with no pixels. Its mask and opacity limit where and how strongly it
  applies. `Document::paint_layer_mask` adds a stroke to a layer's mask.
  Adjustment layers are Studio's and stay out of PSF Guard's settings.
- **View.** Two more subjects beside a channel and Combined: one layer on
  its own, and the layers up to a layer. An adjustment layer alone has
  nothing to show, so it is shown over the layers beneath it.
  `ViewPlan::stack` lists the layers a blended view draws, bottom first.
- **Canvas.** The layer pass is one loop over the stack, per pixel. A band
  layer is stretched, colored and blended; an adjustment layer changes the
  color so far. Both are limited by opacity and by a mask read at the
  pixel. Exposure, curves and saturation are drawn. The masks are bound to
  the layer pass as a third group, and the mask pass runs first.
- **Panes.** In Combine: add Exposure, Curves or Saturation above the
  selected layer; an amount slider; **This layer**, **Up to this layer**
  and **All layers** to pick what the canvas shows; the mask brush paints
  the selected layer's mask; **Remove mask** and **Remove this
  adjustment**.

Tried on the Sh2-157 stacks: an Exposure layer above the three channels,
a painted stroke as its mask, and the amount at +1.96 stops. Only the
stroke brightened.

Not built: clarity, which needs a blurred copy of the image so far;
computed masks on layers; moving a layer by dragging; Finish steps as
adjustment layers, so there are still two ways to adjust; heal inside the
stack. The exposure, curves and saturation math is the spike's own shader
code, standing in for Seiza's as before. A frame draws at most 12 layers
and 7 masks.

### What it changes in the model

1. **A layer is a chain, not a band with a color.** Source, linear steps, its
   own stretch, display adjustments, then how it enters the stack. The
   Stretch stage stops being one boundary for the whole document. Its pane
   edits each layer's stretch, with a default that new layers take.
2. **Layers and sources are separate.** A source is a band or the result of
   a step. Any number of layers may read one source, so NII can appear
   twice with two mappings. The document already lets a layer name a step's
   result; it needs the same for a band used twice.
3. **Some nodes take several inputs.** Continuum subtraction takes a line
   band and a continuum band. A dynamic palette takes every band it mixes.
   Star recombination takes a starless image and a stars image. A layer over
   the layer beneath cannot express these. The stack needs mix nodes whose
   inputs are named, as the design's graph of typed nodes already says; the
   fixed lists of steps in the scaffolding are a simplification of it.
4. **Combining is not only display-referred.** Continuum subtraction and
   star color correction work on linear samples. They belong to a linear
   part of Combine, before each layer's stretch, and the domain check must
   allow a layer's chain to cross from linear to display inside the stage.
5. **A color mapping is a rule with settings,** not three numbers: a fixed
   color, a wavelength, or a palette that reads other bands.
6. **Groups** carry a mask, an opacity and a blend mode for the layers in
   them, so a star group and a nebula group can be handled as two things.

### What it changes on the canvas

The spike's shader goes through at most eight layers, each one band with a
color, blended onto the layer beneath. That cannot draw a mix node or a
group. The likely form is a shader written from the document's graph: one
function per node, composed in order, compiled again only when the graph's
shape changes and not when a setting does. Settings stay in uniforms, so a
slider still costs nothing to move. Every band is already in each tile, so
a node may read any band at a pixel.

Heavy nodes stay off the canvas: star separation and catalog star colors
are tracked jobs whose results are stores, read as sources.

### Order to build, when the time comes

1. Per-layer stretch, and a band used by more than one layer.
2. Mix nodes on the CPU model, with continuum subtraction and LRGB with a
   luminance amount as the first two.
3. The shader written from the graph, with those two nodes and groups.
4. Dynamic palettes: Foraxx as the first, moved from the existing preview
   pipeline with its output held equal.
5. Star composition and the Gaia correction pass as sources and layers.
6. Wavelength mapping for Sloan and other filter sets.

Each step that moves an existing pass must keep its output and cache keys,
as [pipeline parity](#what-to-investigate-first) requires.

## One tree, palettes and split panes (2026-11-25)

The first panes had five separate choices that each changed the canvas: a
stage rail, a selected step, and three button groups for what to show, up to
where and with which stretch. Layers were the inputs themselves, named by how
many bands a store had, so a narrowband store was labelled R, G, B. This
section records what replaced that. The rules live in
`crates/psf-studio-core/src/studio/place.rs` and
`crates/psf-studio-core/src/studio/palette.rs`, which know of no toolkit, so a
web canvas would lay out the same tree and draw the same panes.

Photoshop's and Affinity's layer panels are the guide where they agree:
the top layer is listed first, each row has its own switch, an edit that
belongs to one layer is indented under it, and rows move by dragging.

### Inputs and layers are different things

- An **input** is a channel stack, named as the store names it: `ha`,
  `oiii`, `sii`, `luminance`, `red`, `green`, `blue`. A person reads them
  as Ha, OIII, SII, L, R, G, B. A store that records no names gets them by
  its band count.
- A **layer** shows one input in one color with a blend mode. Several
  layers may show the same input: Ha as red and Ha as luminance, or RGB
  stars over a narrowband picture.
- A **palette** is a starting set of layers for the inputs a document has:
  RGB, LRGB, SHO, HSO, HOO, and two tonal variants (SHO in gold and teal,
  HOO in red and teal). A new document gets the palette that uses the most
  of its inputs. Choosing another palette replaces the layers that show an
  input, keeps each one's mask and own edits where the input matches, and
  keeps every other layer above them.
- A layer's color is **any hue and saturation**, not only pure red, green
  or blue. The color's brightness is the layer's share of the sum: a
  palette scales its layers so their sum is full scale in its brightest
  component, and “Balance the layers' colors” does that again after a
  person changes hues.
- `BlendMode::Luminance` takes the layer's brightness and keeps the color
  beneath it, which is how the L of LRGB goes on.

### Palettes that follow the signal

Some narrowband palettes give a color to an input only where another
input is strong. Foraxx is the common one. Its SHO form is:

- red is SII where OIII is strong, and Ha elsewhere;
- green is Ha where both Ha and OIII are strong, and OIII elsewhere;
- blue is OIII.

"Strong" is the power of inverted pixels of the stretched samples: a
value `x` from 0 to 1 becomes `x^(1 - x)`, which lifts faint signal.

Studio builds this from layers and **shared masks**. A shared mask
(`SharedMask`) belongs to the document, not to one layer. At each pixel
it is:

1. the product of one or two inputs' stretched samples;
2. shaped by `MaskShape`, and raised to the mask's **reach**;
3. **smoothed** by a Gaussian blur, so the inputs' noise does not become
   speckle in the layers behind the mask;
4. **touched up** by strokes that set it to 1 or to 0.

A layer is behind a shared mask or its inverse (`MaskRecord::Shared`). A
Foraxx palette is then five ordinary layers and two masks: SII as red
behind the OIII mask, Ha as red behind its inverse, and so on. Because the
two layers use one mask, a change to the mask keeps them consistent: their
shares of red still sum to the whole. Two layers behind a mask and its
inverse keep their full color; “Balance the layers' colors” leaves them
out.

- **SHO, Foraxx** and **HOO, Foraxx** are offered with the other palettes.
  A plain palette stays the default.
- **Masks are remade from the palette's inputs.** A palette has slots,
  named after the inputs they show to start with. The document records
  which input each slot shows (`Document::palette`). Giving a slot another
  input (`Document::set_palette_input`) remakes the layers and the masks
  that use the slot. Each layer keeps its color, opacity, own edits and
  place; each mask keeps its reach, smoothing and touch-ups.
- **A mask follows its inputs without being remade.** It reads each input
  with the stretch the view gives that input, at every frame.
- **Tweaking a mask by hand:** a mask has its own row in the tree, under
  Masks. Its controls set the inputs, the shape, the reach and the
  smoothing. The mask brush adds to the mask or takes away from it. A mask
  a person gives other inputs is theirs: a palette no longer remakes it.
- **Seeing the result:** with a mask selected the canvas shows the mask
  in gray, or the final picture. The Input and picture split shows both.
- Any layer, group or adjustment layer can be put behind a shared mask in
  its controls, under **Shared mask**.
- Choosing another palette removes the masks the old palette made and
  keeps painted masks.

**Smoothing is a difference from Seiza as released.** Seiza's Foraxx
composition, which PSF Guard's Foraxx palettes use, computes the mix at
each pixel with no smoothing, so OIII noise shows as speckle in blue and
green. A new shared mask is smoothed by 4 pixels.

Seiza gets the same step in theatrus/seiza#519, not yet merged:
`ForaxxOptions::mask_smoothing`, a Gaussian blur of the two blend factors
in pixels, 0 by default so existing output is unchanged. Two things differ
from the canvas and must be settled before PSF Guard renders a Studio
document with it: Seiza's kernel reaches four standard deviations and the
canvas samples three; and Seiza blurs at full resolution, where the canvas
blurs at the zoom on screen.

These palettes are meant for stretched, starless inputs. With stars in
the inputs, the stars take part in the masks.

### Color tones

A palette is a starting point. Each layer that shows an input has its hue
and saturation in its own controls.

Until 2026-12-02 a Combined row under Final picture listed every layer's
hue and saturation, the palette of the layers in no group, a table of the
tools by input and Balance colors. Steps on the picture are layers, so
Combined and Final picture showed the same picture, and the top layer's
row shows every layer blended. The row and those four controls are gone:
each repeated a control of a layer, a group or an input, and Balance
colors was not useful. `Row::Combined` and `Place::Combined` remain as
values; a remembered selection of Combined opens on Final picture.

The Finish stage went the same day. A document an earlier build wrote
with Finish steps opens with each as an adjustment layer on top of the
stack (`adopt_adjustment_layers`), so the stage is always empty once a
document is open. `Row::Finish`, `Place::Finish`, the tree's Finish rows,
the scene's drawing of Finish steps and `LateOn::Picture` are removed,
and `insert_step` refuses the stage. `StageKind::Finish` remains: it is
a stage of the stored document, the name the control socket gives a step
on the picture (`stage: "finish"`), and the kind the scene gives an
adjustment layer's step when it decides how to draw it.

### What is being edited is always shown

A line under the top bar states what is selected, what it applies to, and
what the tool in hand will change: “the mask OIII signal, shared by 2
layers · The mask brush takes away from this mask.” While a mask is
selected, or the mask brush is in hand, the line is marked in amber and
reads “Editing a mask”, because a stroke then changes where layers show
and not the picture itself.

### One tree

The left pane is one tree. Since 2026-11-29 the whole tree reads bottom to
top, as a layer panel does, under one rule: **a row uses everything below
it.** `tree_rows` in `studio/place.rs` gives the rows in the order they are
on screen, and the app's tree, its tests and the control socket's `tree`
all read that one list. Top to bottom:

1. **Picture.** The final picture; the Finish steps of a document from
   before steps on the picture were layers, the last to run on top; then a
   row for the combined picture, right above the layers it combines.
2. **Combine.** The layers, top first. An edit that belongs to one layer
   (an adjustment or a heal) is indented under that layer and reads
   “Ha as gold only”; a layer's edits are listed with the last to run on
   top. An adjustment layer sits between layers and reads “every layer
   beneath.”
3. **Masks.** Between the layers they limit and the inputs they are made
   from, which is where the rule puts them. A layer panel keeps a mask
   beside its layer; these rows are that list gathered in one place, so
   they stay next to the layers and not under the inputs.
4. **Stars and lines.** The stars and the lines the tools took out of the
   inputs, each a group as an input is. The bottom row of such a group
   says what was taken from which input: “Stars from Ha”, “Line from
   OIII” (`stack_label`). This part starts open; a person can fold it, and
   the choice lasts while the window does, as an input's fold does
   (`TreeFolds`).
   They are listed above the inputs, because a row uses the rows below
   it and these are made from the inputs.
5. **Inputs.** Each input is a group. Its own row (`Row::Input`) is the
   input as the layers receive it: after every step of its own that is on
   (`Place::InputResult`). Its steps follow, the last to run on top: its
   own steps, and the shared steps it has no own step in place of. A
   shared step's row reads “every input”; an own step's reads “Ha only.”
   Its bottom row, **Stack** (`Row::InputStack`), is the channel stack
   before any step. Stack has no switch and cannot be moved or removed:
   every step of the group starts from it. Its inspector shows what is
   known of the file (`prepare::stack_facts`); the input's own row is
   about the input as a whole: where it goes, its tools and the steps to
   add. An input's steps and its Stack are folded away until a person
   opens them or selects one.

A new step or layer runs after the ones its group has, so its row appears
at the top of the group, and the selection moves to it.

**Setup is not in this order.** It draws nothing, so it is not a row that
uses the rows below it. Its row is fixed at the foot of the pane and does
not scroll with the tree.

A selection stored before the Stack row existed, `{"input": "ha"}`, still
reads as the head of the input's group, which now shows the input after
its steps. A pane pinned to an input as stacked,
`{"input": {"channel": "ha", "after": null}}`, still shows the stack.

Two other orders were considered and rejected:

- **Inputs top to bottom, layers bottom to top.** This is what the tree
  had until 2026-11-29, with each input's steps turned over on 2026-11-28.
  The tree then read downward from the inputs to the layers, upward within
  the layers, and downward again to the final picture. A person had to
  know which part they were in to know which way “above” ran.
- **Everything top to bottom**, the first row first and the final picture
  last. One rule, but the layers would read against every layer panel a
  person knows, where the layer drawn last is on top.

Reading everything bottom to top keeps the layer panel's order and gives
the rest of the tree the same one. Its cost is that Setup, where a person
starts, is no longer the first row, which is why Setup left the order.

A person selects a `Row`. The right pane shows that row's controls, and
starts with the row's name and one line that says what the row applies to.

### An adjustment applies to one layer or to the stack

- **One layer only:** the adjustment is a step of that layer
  (`LayerRecord::steps`). It changes the layer before the layer is blended,
  and moves with the layer.
- **Every layer beneath:** the adjustment is a layer of the stack
  (`LayerSource::Adjustment`). It changes the blend of the layers under it.

`Document::attach_adjustment` and `detach_adjustment` turn one into the
other, keeping the settings, the mask and the opacity. A step has an
opacity of its own for this. Dragging does the same: an
adjustment dropped on a layer becomes that layer's own; dropped between
layers, it changes every layer beneath. Any layer dropped between layers
moves there.

A heal belongs to where the selection is: the selected input, the selected
layer, or the whole picture. A heal of an input changes the input's samples
before its stretch, wherever that input is shown. A heal of a layer changes
the stretched layer before the layer's adjustments. On the canvas a layer
with heals of its own is first drawn into a surface-sized image of its
samples, so a heal can copy them from another place.

### Groups and clipping

A **group** is a layer with no pixels of its own (`LayerSource::Group`).
Its members are the layers directly beneath it that name it in
`LayerRecord::group`. The members blend together on their own, starting
from nothing; the result is then treated as one layer, with the group's
opacity, blend mode, mask and own adjustments. An adjustment layer inside a
group changes the members beneath it and nothing outside the group.

- **Put in a new group** wraps one layer. The new group takes that layer's
  blend mode, so grouping one layer does not change the picture.
- A layer joins a group when it is dragged onto the group's row, or into a
  gap inside the group. It leaves when it is dragged to a gap outside.
  `Document::place_layer` does both, and moves a group with its members.
- **Ungroup** keeps the members where they are. The group's own mask and
  adjustments go with the group.
- The document keeps a group's members together after every change to the
  stack. A group holds no group.

The stack stays one flat list, bottom first, so finding, masking and
adjusting a layer work the same inside a group as outside. The view plan
marks where a group's members start and end (`StackEntry::GroupBegin`,
`GroupEnd`). A view that stops inside a group shows the group as far as it
goes; one member alone is shown as it is, not as its group blends it.

A palette's layers read top down in the palette's order, as the rest of
the flow does: R, G, B and Ha, OIII from the top. The palette lists them
bottom first, so each run of added layers is stacked in reverse; adding is
the same in any order, and a layer of another blend, such as luminance,
keeps its place on top. A document saved before stacks them the other
way; Studio turns such a run over as it opens the document
(`Document::list_palette_layers_top_down`) when the run is still in the
palette's order, all added, none clipped and with no clipped layer above.

A layer may be **clipped to the layer beneath it** (`LayerRecord::clipped`).
It then shows only inside that layer's mask, and not at all while that
layer is hidden. The layer beneath is the nearest one in the same group
that is not itself clipped and is not an adjustment; for a layer above a
group, that is the group. Every layer here covers the whole frame, so
clipping to a layer with no mask changes nothing.

**Every mask has a row.** The tree's **Masks** section lists the shared
masks first, then one row for each layer or group that a mask limits, top
of the stack first (`layer_masks`, `Row::LayerMask`):

- a layer with a mask of its own: "Ha's mask";
- a layer clipped to another: "Stars, clipped to Ha", or "Stars's mask,
  clipped to Ha" when the clipped layer has a mask too. The row's second
  line lists what the mask is made of. When the layer beneath has no mask,
  that line explains that the clip lets the layer apply everywhere, or,
  for a layer with a mask of its own, that the clip limits it no further.

A layer that nothing limits has no row. Selecting a row shows the mask in
gray, white where the layer applies, as the compositor applies it: the
layer's own painted strokes with their blur, times its shared mask, times
the painted and shared masks of the layer it is clipped to. The pane draws
it with the compositor itself, as one white layer over black with the same
mask entries the layer has (`Subject::LayerMask`, in `psf-studio-scene`'s `scene.rs`), so the
canvas and the engine agree and a clip is drawn as the product it is. A
brightness range follows the picture beneath the layer and is not drawn in
this view; the pane's "Not drawn" note lists it. **Picture** in the row's
controls shows the final picture instead, and **Mask** goes back.

With the row selected, the mask brush paints the layer's own mask, as it
does with the layer selected. For a clipped layer that means the clipped
layer's mask, never the mask of the layer beneath: the row's controls have
a button that selects that layer. The row's controls also show whose mask
it is, list its parts, and offer **Stop clipping**.

A mask row is a row like any other (`Row::LayerMask`, `Place::LayerMask`),
not a view setting: a pane can be pinned to it, the pane's label shows
whose mask it is and what white stands for, Studio reopens a document on
it, and History returns to it. The row is gone once nothing limits the
layer. **Undo stroke** on a mask's only stroke leaves the pane on the layer,
white everywhere, so the next stroke starts a new mask; **Stop clipping**
on a layer with no mask of its own, and an undo in History that removes
the mask, select the layer.

The control socket's `paint` command (`studio_paint` in the MCP server)
paints one stroke of the mask brush on the selected row, and `sample` with
`pane` renders what a pane shows on the CPU, so a mask row's values can be
read from the engine and compared with the canvas's loupe. On the M 27
stacks on 2026-11-28 both gave 0.4 along a 40% stroke of two segments and
where a second 40% stroke crossed it, 0.5 where a 50% erase crossed a 100%
stroke, and, for a layer clipped to another, 0.8 and 0.4 where its own
mask of 1.0 and 0.5 met the other layer's 0.8.

### A pane shows a place

A canvas pane shows a `Place`: the result up to and including a row. A
pane follows the selected row unless it is pinned, so there is one choice
to make, not one for what to edit and another for what to look at.

- An input's own row shows the input after every step of its own that is
  on (`Place::InputResult`); a step row shows the input after that step;
  the input's Stack row shows it as stacked (`Place::Input` with no step).
  An input with no steps is drawn the same on its own row and on Stack.
  The row before an input's own row, for a before and after, is its Stack.
- A layer row shows the stack up to that layer, or that layer alone.
  **Show: Stack | Only**, first in the layer's inspector, chooses which.
  A layer of one input shown alone is drawn in gray at full strength,
  without its color, opacity or blend mode, so its tones can be judged as
  the input's own. A group shown alone keeps its colors, as its members
  blend together (`ViewPlan::gray`).
- A row for one layer's own edit shows that layer alone, with its own
  edits up to and including that one (`Place::LayerEdit`). The row before
  it is the same layer without the edit, so a before and after of one edit
  compares like with like.
- A place before an input's stretch is drawn with the view stretch, and
  the pane's label has a marker that says so (`Place::stretch_shown`): see
  "Which stretch draws a pane". There is no separate stretch choice.

`Place::view` gives the `View` that `plan` already turned into what a
canvas draws, so the earlier
[view rules](#what-the-view-shows-and-how-a-person-picks-it-2026-11-25)
still decide which steps and stretches apply. Their three button groups
are gone.

### Split panes

`Split` divides the canvas, and `panes` chooses each pane's place from the
selection:

| Split | Panes |
|---|---|
| Selected row and final picture (the default) | The picture as the selected row leaves it, and the final picture. |
| Before, selected row and final picture | The picture one row before the selected row, the picture as the selected row leaves it, and the final picture. |
| Wipe between before and selected row | Both in one pane, with a divider a person drags: one row before the selected row on its left, the selected row on its right. |
| Selected row only | The picture as the selected row leaves it. |
| Final picture only | The final picture, whichever row is selected. Added 2026-12-02; its stored value and control socket name is `final`. |

Until 2026-11-28 the four were named With final, Before, after, final,
Wipe and Single, which did not say what "before" and "after" were
relative to. The stored values and the control socket's names (`one`,
`with_picture`, `before_and_after`, `wipe`) are unchanged.

Every split but Selected row only and Wipe ends with the final picture,
so an edit's effect on the result is always in view; the panes before it follow
the click. A pane is not repeated: with the final picture selected,
Selected row and final picture is one pane. Pinning a pane keeps it on a
place of the person's choice, such as a stage to compare against. “Input
and picture” and “All inputs” are gone: the first is Selected row and
final picture with an input selected, and the second showed panes that
did not follow the selection.

### Several stacks of one channel (2026-12-01)

A target can have several current stacks of one channel, such as H-alpha
at two exposure lengths. A picture opens them all:

- The stack with the most integrated exposure is the channel's input by
  its plain name, `ha`. Each further stack is numbered: `ha.2`, `ha.3`.
  What a tool makes from one is named the same way: `ha.2@stars`
  (`studio/input_name.rs`).
- The stacks with one number are a set, with groups of their own:
  `red.2`, `green.2` and `blue.2` are `rgb.2`.
- A numbered stack is an input only. The default picture, its recipes and
  its layers are made from the first stack of each channel. A numbered
  input starts with a copy of the first stack's own steps, and its set
  with a copy of each step for the first set's group and for that
  group's stars (`Document::add_numbered_input`). The copies are the
  set's own from then on, so short exposures taken for the stars can be
  stretched another way than the long ones. A star removal is added to a
  group when a layer shows its stars, for any group; a numbered set has
  no layer by default, so a person adds the star removal to it.
- A picture's sources folder lists the stacks in order: the first of each
  channel, then the further ones. A picture opened again keeps that
  order, so an input keeps its name when the target gains a stack.
- A person reads a channel's stacks by what tells them apart
  (2026-12-15). The document keeps a note for each stack
  (`Document::set_stack_notes`), and a stack with a note reads as its
  channel and the note, “Ha 60 s”, where it read “Ha 2”. The note is the
  exposure length of the stack's frames, which the sources folder records
  for a stack PSF Guard made in a project that separates exposure groups
  (`prepare::stack_notes`). A channel's stacks get notes only when each
  has a length and no two lengths are the same. The app reads the notes
  each time it shows a picture's store, so a picture saved before takes
  them the next time it opens. The stored input names (`ha.2`) do not
  change. A name a person gave a stack comes first, and the comet set's
  stacks stay “R comet”. Not done: a note for masters made outside PSF
  Guard, which record no length; a note for two filters that are one
  channel, whose stacks can have the same length; a name for a set's
  groups and sums, which still read by number; and the saturated stars
  mask of a stack, which keeps the name it was made with.

The store is prepared a set at a time (`prepare.rs`, `stack_sets`). The
preparation is keyed by channel role and takes one stack per role, so
each further set goes through the same code with its stacks standing in
for their channels, by their plain names (`Document::for_stack_set`). A
channel the set has no stack of is filled with the first stack, so a step
that reads another channel, such as continuum subtraction, has one to
read. Every set is registered onto the first set's grid
(`RegisteredChannels::prepare_on`). The set's own planes then join the
store under their numbered names, and the first set's planes it was
prepared with are dropped. Color calibration runs for each set.

Not built yet: choosing which stack is first by hand; the server's label
for a numbered input, such as "Ha (60 s)", in the tree; and a faster
preparation that does not prepare the first set's channels again for
each further set.

### A comet's stacks (2026-12-05)

A comet target has two stacks of each channel: one made on the stars and
one made on the comet (see
[Comets](../STACKING_PREVIEWS.md#comets)). A picture opened from the server
takes the comet stacks as one more numbered set after the star sets, so
`red.2`, `green.2` and `blue.2` are the comet when the target has one star
stack of each channel. `Document.comet_set` stores which set is the
comet's; `comet_stacks_of_target` picks one comet stack for each channel
and leaves the set out when the channels have unequal numbers of star
stacks, since the comet's number would then differ between channels.
Pictures opened from files take no comet stacks.

`Document::input_label` is the name the picture shows for an input:
`red.2` is "R comet" when set 2 is the comet's and "R 2" otherwise, and a
person can name a stack (`Document::rename_input`, stored in
`input_names`). The tree, layer names and step descriptions read it there,
never `channel_label`, which knows nothing of the comet set. A rename
also renames each layer of the stack that still has its automatic name.

A comet stack cannot be registered on its stars: they are trails. Its
set is placed by its twins, the first set's stack of the same channel,
which holds the same frames stacked on the stars
(`channels::CometPlacement`). Each comet stack is first moved by the
comet's motion to where the comet was at the first comet stack's moment
(`CometMotion::shift_to`, from the stack's `CMTRATEX`/`CMTRATEY` and
`CMTJD` cards), then by its twin's registration onto the grid. The twin's
polynomial warp is not applied: it was fitted to the stars, not to the
comet.

The **Comet over its stars** recipe has two parts:

- **Comet**: the comet set's red, green and blue through the RGB
  palette, with a StarXTerminator star removal on the set's group and on
  `rgb`, so the trails leave both.
- **RGB stars**: the first set's stars (`rgb@stars`), over the comet.

It is listed first for a picture with a comet set, and refused for one
without (`Document::recipe_fits`). The server's own picture render reads
the same stacks: its catalog lists comet stacks in `comet_candidates`,
apart from the star stacks, and a stack fingerprint records whether it
was the comet's (`StackFingerprint.comet`).

### Above a stretch's white (2026-12-02)

A stack holds physical values, and a stretch works on values from 0 to 1.
Seiza's default range puts 1 at the 99.9th percentile, so one pixel in a
thousand is above it: the cores of stars and of a bright nebula. On six
real stacks of 61 megapixels that was about 61,000 pixels of each channel,
at up to 156 times the white, and between 2 and 6,447 of them were
saturated. Outside HDR a stretch ended at 1, so all of them were drawn as
white and no later step could bring them back.

The range stays where it was, so a curve means what it did. What changed
is what happens above the picture's Knee. Outside HDR the first stretch of
an input now continues as Seiza's tail with no headroom: a roll-off that
reaches white at the band's brightest sample. In an HDR picture the same
tail reaches the top of the headroom, as before.

- **The canvas** (`BandStretch::transfer_noting`) draws the first stretch
  as a `TailedCurve` whether or not the picture is HDR. The tail's white is
  the scale the band's tiles are divided by, which bands stretched together
  share. A generalized hyperbolic stretch's own HDR settings are left out
  of the roll-off: they have no sliders outside HDR.
- **Layered stretches.** The HDR layered stretch runs with no headroom, in
  a store's stretched planes and in PSF Guard's previews
  (`StackStretchRequest::config`). Seiza ended its tail at the brightest
  large structure, measured at a quarter of the resolution, which star
  cores are far above; theatrus/seiza#546 ends it at the brightest sample.
  The plain layered stretch runs as the HDR one without core compression,
  unless it compresses star cores itself, which the HDR one cannot do.
- **The turn.** With no headroom the tail turns from the curve's slope to
  its own within `seiza_stretch::ROLL_OFF_RELAX`, a quarter of a
  natural-log unit, and under a steep curve within less. At Seiza's
  default of 1 the tail was within a ten-thousandth of white for nearly
  every pixel above the range's white.

On the real OIII stack, the default stretch alone: the median and 99th
percentile of the nebula's core are unchanged (0.249 and 0.442), and the
pixels at 0.9999 or above fall from 55,610 to 3.

`SCENE_VERSION` went to 2 and `seiza_stretch::OUTPUT_VERSION` to 0.7.0 with
this, and a store that keeps stretched planes has another key, so pictures,
previews and those planes are made again.

**Still open.** A second or later stretch of a chain, and a layered stretch
that compresses star cores, end at 1 as before.

### The Star stretch's Preserve highlights (2026-12-02)

Seiza's star stretch, `g x / (1 + (g − 1) x)` with `g = 3^amount`, is run
on each channel. At the starting amount of 5 a star a tenth as bright as
the brightest is at 0.96 in every channel, so every bright star was white.

`preserve_highlights`, from 0 to 1 and 0.5 when a step does not give it,
keeps the curve up to a knee at `0.95 − 0.65 · preserve` of white and
rolls off above it to white at the brightest star
(`derived::star_sdr_curve`, the same tail with no headroom). At 0.5 a star
a tenth as bright as the brightest is at about 0.8. It is one curve per
channel, so it is drawn live on the canvas like the amount, and the plane
of stretched stars that Star reduction and the HDR boost read holds it too.

The curve is still run on each channel. It keeps the channels' difference
in a core, and it flattens a bright star's glow toward gray at a high
setting.

### Keep star color (2026-12-02)

A curve run on each channel draws a bright star's channels together, so
its core is white whatever its color. `keep_color` on a Star stretch, off
when a step does not give it, runs the curve on the brightest channel at
each pixel and gives the star one color (`derived::stretched_stars`):

1. The stars are found with Seiza's `StarPatches`, on the brightest channel
   as Seiza's star stretch draws it at its starting amount, so the same
   stars are found at any setting.
2. A star's color is the sum of each channel over all of the star but its
   core, the pixels above half of its peak, as shares of the brightest.
3. Every pixel of the star is the curve of its brightest channel times the
   star's share for the channel. A pixel of no star keeps its own
   proportion.

It is one color per star and not per pixel because of what three real
stacks, registered by PSF Studio, measure: red stars are 7% narrower than
green ones (10th to 90th percentile 0.75 to 1.19), red sits 0.35 px inward
of green at the left and right thirds of the frame, with 0.61 px RMS over
7,534 stars, and a core that clipped has the gains' tint. Per pixel, each
of those shows as a colored ring or a pink or cyan core.

The plane is worked out from the whole image, as with a Star reduction,
so the curve is not drawn live while this is on. Faint stars inside a
bright star's glow are part of its patch and take its color.

### Clipped star cores after color calibration (2026-12-02)

A star's core clips in the frames, at a different level in each channel
once the stack scales them, and color calibration's gains tint it. PSF
Guard rendered those pixels neutral (`seiza_compose::neutralize_clipped`),
which made every star bright enough to clip white in the middle.
`calibration::recolor_clipped` now gives each clipped pixel the color of
the unclipped light around it (`seiza_compose::recolor_clipped`,
theatrus/seiza#546), and `STACK_COLOR_CACHE_VERSION` went to 18, so PSF
Guard's color previews are made again.

PSF Studio's own Color calibration step does not read the clipping maps
yet: it measures gains and applies them, so a clipped core keeps the tint
the gains give it.

### Pixel math masks (2026-12-02)

The user asked for pixel math in the manner of PixInsight's PixelMath:
masks made from it, an adjustment layer of it, and the Foraxx palettes'
masks shown as expressions a person can change. Both are built; the
adjustment layer has its own section.

The language is `seiza_compose::pixel_math` (theatrus/seiza#546):
`Expression::parse` reads an expression into a short stack program,
`Expression::value` runs it for a pixel, and the layers shader runs the
same program (`run_program` in `layers.wgsl`), so a mask is drawn live.
A `seiza_compose::picture::ComputedMask` carries the expression in place
of the product of its reads and `power_of_inverse`; `reach`, the
smoothing, the touch-ups and the inversion apply after it as before. The
GPU draws four reads a mask and 256 program steps a draw.

In the document, `SharedMask::expression` holds the text, and
`SharedMask::inputs` the inputs it names in the order it first names
them, which is the order the scene hands their stretched samples over
(`Document::set_mask_expression`). A mask with no expression is the
product and `shape` as before, so documents and their renders are
unchanged; `SharedMask::pixel_math` writes that mask as the equivalent
expression for the inspector to show. The Foraxx blend factor
`p ^ (1 - p)` is `p ^ ~p`; a test holds the expression's render to the
built-in mask's.

A name is an input's role name in any case. `Ha stars` is `ha@stars`, and
red is `red`, since its label `R` is not its role name.

The inspector's field appends and deletes at its end, as the picture's
name field does: the app has no text editor with a cursor yet.

### The Pixel math adjustment layer (2026-12-02)

The user chose an adjustment layer that reads "picture beneath + inputs,
as named", limited by a mask and a clip as other adjustments are.

The step is the operation `Pixel math`, with settings `red`, `green` and
`blue`, each an expression (`Document::set_pixel_math`). `r`, `g` and `b`
are the picture beneath; any other name is an input. It is one of
`PICTURE_STEPS`, so it is added as an adjustment layer and takes an
opacity, a painted mask, a shared mask, a range mask and a scope from the
layer, with no code of its own for those.

Seiza draws it as `FinishKind::PixelMath`
(`seiza_compose::pixel_math::PixelMath`, theatrus/seiza#546). The scene
builds the step with a stand-in read for each input its expressions name
(`pixel_math_step`), then, once the layers are laid out, gives each name
its band and a row of the stretch tables, as a shared mask's inputs get
theirs (`read_band!`, `Scene::math`). `canvas::picture` puts the real
reads in when it builds the picture, since a row's stretch is resolved
then.

The GPU reads a step's inputs from a computed mask's slot, so a draw
holds eight masks and steps with inputs together, and a mask or a step
reads eight inputs (`MAX_COMPUTED_READS` in Seiza's GPU compositor). A Finish step has only the picture, with no tiles, so the scene
keeps a Pixel math step that reads inputs in the stack and does not move
it to the Finish steps with the other steps on top.

The step's `mode` is `rgb`, one expression (`rgb`) run for each channel
with `t`, PixelMath's `$T`, as that channel beneath, or `split`, the
expressions `red`, `green` and `blue`. Each keeps what was written in it
(`pixel_math_expressions`, `Document::set_pixel_math_split`). A step with
no `mode` and a channel's expression is split: the first build wrote such
steps.

**Result (2026-12-02).** The user chose to keep the result as computed
by default, with a true rescale as the option when it leaves the range,
over a roll-off for each pixel. The step's `result` is `computed` or
`rescale` (`Document::set_pixel_math_rescale`). Seiza's step takes `fit`,
the lowest and highest value of its result over the whole picture, and
maps the range from the lower of that lowest and 0 to the higher of that
highest and the picture's peak onto 0 to the peak (`PixelMath::rescale`).

The range is measured, every pixel read (`math_range`): the picture up
to the step, with the step unscaled, at full opacity and behind no mask,
is rendered on the CPU into a sink that keeps the extremes. A scene keeps
ranges by `Scene::range_key`, a hash of everything beneath the step, in a
cache its bands share (`Bands::math_ranges`), which is empty again when
the bands are read anew. `render_document` measures before it renders.
PSF Studio measures from `follow_derived`, one step at a time, and draws
the canvas again when a range arrives; until then the step is drawn as
computed.

The range is measured over the rectangle every input covers, the store's
automatic crop (`math_range::measured_region`): outside it some input has
no pixel, the CPU gives no number there and the GPU gives black, so the
two would not agree, and the picture there is not a result of the
expressions.

In PSF Studio the render thread measures on the GPU (`RangeRequest`,
`ProbeSlot::Fourth`): the picture up to the step is read back at full
resolution in patches of 512 pixels, eight at a time, with the sampler
the output stretches' patches use, and the extremes are kept as the
patches return. That took 2 to 3 seconds on a 26-megapixel picture where
the CPU took 8. The readback is half floats, so the range is right to
about one part in a thousand, where the CPU's is exact. A request is for
one scene version, whose inputs the picture's are; when the canvas moves
to newer scenes the measuring starts again. A picture the GPU would draw
otherwise than the CPU (`GpuScene::left_out`), or a readback that fails,
is measured on the CPU on a thread of its own, as exports and the server
always measure. The activity list shows the
measurement and its progress.

One shader runs every expression: `run_program` in Seiza's shaders reads
a layer's program from the uniform data, so a new expression compiles
nothing, and the GPU works every pixel at once. On the CPU the same
program is run for each pixel, tiles in parallel. Timed on one thread
over 26 million pixels, one channel: 0.44 s for `a * 2 - 0.3` and 1.3 s
for a Foraxx blend factor and mix. So of the 8 seconds a measurement
takes on such a picture, pixel math is a small part; the rest is the
layers beneath, stretched and blended on the CPU.

The user asked why the canvas did not read the full stretch of an input
stretched with Layered. It could not: a mask's read was a band and a row
of the stretch table, which holds a curve and no maps. A read now carries
the place of a layered stretch as well (`row + 256 * (place + 1)` in the
read's fourth float), and the shader runs it past the row as it does for
a layer (`layered_at`). Layers, masks and steps that read one input the
same way share one of the twelve places. That sharing first failed on
real stacks: a stretch's maps hold samples that are not numbers where no
frame covers the picture, so by the numbers' own comparison no read
equalled another, and `LayeredMaps` now compares by bits.

**The editor (2026-12-02).** The user asked for "a syntax highlighted
pixel math editor with some autocomplete for functions" and templates
"that look like other adjustment layers as canned examples".

`math_editor.rs` in the app holds the text and the cursor
(`MathEdit`), which the inspector draws (`Studio::math_field`) for a
mask's expression and for each expression of a Pixel math step. Seiza
reads any text, finished or not, into stretches (`pixel_math::spans`):
numbers, names, functions, marks, and what the language has no word for.
The editor decides what a name is, since only it knows the picture: a
value named earlier in the text, the picture beneath a step, an input, or
none of these, which is drawn as wrong. The offers for the name being
typed are the picture beneath, the inputs and Seiza's
`pixel_math::FUNCTION_HELP`, which a Seiza test holds to the functions the
parser reads. An input is written as a person reads it where that is its
role name in other capitals, and by its role name otherwise.

The templates are `PIXEL_MATH_TEMPLATES` in the core crate, each with the
inputs it names; `Document::pixel_math_templates` lists those a document
can fill, and a test parses every one. The Exposure and Saturation
templates are those adjustments' own arithmetic: Exposure multiplies by 2
to the stops, and Saturation moves each channel away from `l`, the
luminance beneath with the working space's weights, which the user asked
for ("proper exposure and sat arithmetic"). A render test holds each to
its adjustment.

An expression can have several lines: Shift-Return starts one, and the
parser ends a named part at the end of its line as at a semicolon
(`tokens` marks a token that follows a line break). The field draws each
character as its own element, so a press on one moves the cursor to
before it (`MathEdit::place`), and a press past the end of a line moves
the cursor to that line's end. A mouse move over a character with the
left button down extends the selection to it. `MathEdit` stores the
selection as an anchor and the cursor, and `MathEdit::go` makes every
cursor move, with or without extending the selection.

`MathEdit` keeps its own undo history: the text and cursor before each
change, with letters typed one after another kept as one change. The
window's Undo and Redo actions (`panes.rs`) go to the editor while an
expression is being edited, because GPUI dispatches a bound key as an
action before the field's key handler sees it. The document's history
is not changed until Return applies the expression. Completions are not
offered while text is selected.

**Removing what is in use (2026-12-02).** The user asked that removing
something other layers use "should warn you and ask for acknowledgement".
`Studio::remove_act` and `remove_warning` do that for a computed mask
that layers use and for a layer that other layers are clipped to: the
first click only shows who uses it and what happens to them, with Remove
anyway and Cancel.

### A view with no stretch (2026-12-02)

The user reported that stars-only inputs viewed before their stretch, with
the view stretch at None, showed every star near 0.99. The stacks were not
the cause: on the Teddy Bear red, green and blue stacks only 5 to 8 percent
of the brightest stars have a flat, clipped top. The range's white is the
brightness one sample in a thousand exceeds, the star peaks are 6 to 9
times above it, and the curve of None, like any first stretch, rolls
everything above the Knee off to white at the brightest sample.

A view stretch of None is now `Stretch::Unstretched`: the band after its
range's black, divided by its brightest sample, with no roll-off
(`BandStretch::transfer_noting`). `layer_stages` makes it only for
`PlannedStretch::Preview`; a Stretch step of None in the document is drawn
as before, since changing it would change pictures.

### The HDR range: mask, overlay and Compress highlights (2026-12-02)

Three parts treat the range above SDR white as part of the picture.

- **A mask by brightness** takes From and To up to `Document::peak()`:
  1 for an SDR picture, and for an HDR one the extended sRGB value of its
  headroom. The stored numbers are brightnesses of the picture, as
  before, so an SDR document reads the same. The sliders, the
  eyedropper, `set_range_mask` and the browser page all scale by the
  peak; the page's answer carries it as `range_mask.peak`.
- **In HDR range**, beside Clipping while HDR is on, draws the picture
  gray and colors each pixel with a channel above 1, amber just above
  white to magenta at the pane's peak. The present shader draws it
  (`display.x` is 2), as it draws Clipping; the two are not shown
  together. The control socket's name is `show_hdr_range`.
- **Compress highlights** is an adjustment drawn by Seiza's roll-off with
  a ceiling (`seiza_compose::roll_off::RollOff::ceiling`): everything
  above the knee comes under **Compress to**, a brightness of the
  picture from 0.25 to the peak of the most headroom, and each pixel
  keeps its color. **Knee** is a share of that level, from 0 to 0.99.
  It is for a bright range the Layered stretch's HDR controls do not
  bring down, and a mask by brightness limits it further. Its settings
  are `ceiling` and `knee` (`detail_steps.rs`).

### Above white: clip or roll off (2026-12-02)

A stretch ends under white, but the finished picture can still go past
it: layers that add, an Exposure, a white balance. The render clips each
channel at the picture's peak, which turns such a star core white.

The user asked for the other behavior to be a choice, with the clip as
the default. `Document::roll_off` is `None` for the clip, or the knee of a
roll-off as a share of the peak (0.3 to 0.95, 0.8 when turned on). The
inspector shows it as **Above white** under **HDR**, with a **Knee** slider
when it is **Roll off**; the control socket's `set_roll_off { knee }` sets
it, and `null` clips.

`Scene::picture` appends Seiza's `FinishKind::RollOff`
(`seiza_compose::roll_off`, theatrus/seiza#546) after the document's
Finish steps, so the canvas and `render_document` draw the same thing. The
pixel's brightest channel follows `start + room * (1 - exp(-(v - start) /
room))`, which leaves the knee with slope 1 and never reaches the peak,
and the other two channels are scaled by the same factor. Seiza sets the
peak the step works up to, so in an HDR picture the roll-off approaches
the top of the headroom.

Only the finished picture has the step. A view of an input, of a layer or
of the picture before a step does not, and neither does the scene the
canvas samples for output stretches and Texture, which come before it.

The web page for a Studio picture has no control for it and no edit
command; a picture saved with the roll-off is rendered with it.

### The second window

**Second window** in the top bar, or **F11**, opens another window with
the picture and nothing else, to put on a second display. A bar in that
window chooses what it shows:

- **Follow selection** shows the row selected in the main window, as the
  main window's own panes do.
- **Final picture** shows the final picture whatever is selected.
- **Pin** keeps the window on what it shows now while the selection
  changes.

**Selected row only**, **Selected row and final picture**, and **Before,
selected row and final picture** set the layout. **Fit**, **Fill** and
**100%**, a drag, a scroll and a pinch set its own pan and zoom, and the
main window's zoom keys work there. The tools stay in the main window:
the second window does not paint, heal or crop.

Both windows draw from one renderer (`psf_studio_render::CanvasId`), so a
tile is loaded and uploaded once for both, and a frame of one canvas
keeps the tiles the other asked for. Each canvas has its own targets and
display transform.

One render thread draws both canvases. On Windows it reads each canvas's
SDR sRGB frame back and sends it to that window as a GPUI image. Each
window has one pending frame, which the render thread replaces if GPUI
has yet to take it.

On macOS the render thread draws a canvas's frame into a
texture of that canvas, the front, in one submission, and a present
thread per window copies the front to the window's surface
(`render/src/present.rs`). Taking a surface's next texture waits for its
display's refresh, so only that window's present thread waits, and a
60 Hz display does not slow a 120 Hz one. The render thread draws a
canvas again once its last frame is presented, or a quarter of a second
after it drew it when the window is covered and nothing is presented.

wgpu refuses to configure a surface while another thread submits work.
The render thread and the present threads therefore take turns
(`GpuTurn`): a thread holds the turn while it submits, a present thread
holds it while it configures its surface, and nobody holds it while
waiting for a display.

A surface whose window is covered has no texture. The present thread
then tries the same front again every 100 ms, so the frame shows as soon
as the window is uncovered.

On macOS the control socket's `set_second_window` (`studio_set_second_window`)
opens or closes it and sets what it shows; `capture` with `window`
`"second"` copies its canvas.

### The top bar and the tool strip (2026-11-28)

The top bar had grown into a row of words with no sign of which were
modes, which were switches and which did something once. It is now in
groups, left to right, with a line between them
(`studio/app/src/panels/top_bar.rs`):

| Group | Controls |
|---|---|
| Picture | The picture's name, **Open** (the start page) and **PSF Guard** (the servers panel) |
| History | Undo and Redo |
| View | The four pane layouts, **View stretch** and **Proof** |
| HDR | The HDR switch, and the stops of headroom while it is on |
| Inspection | Clipping, Signal to noise and the Loupe |
| Run, at the right end | The run's progress, **Stop**, the tools to run with **Run tools**, and Help |

A control's look says what kind it is:

- **A mode** is one of a joined set on a dark ground, of which exactly one
  is lit: the pane layouts, and the tools.
- **A toggle** is a button of its own, lit while it is on: Open, PSF
  Guard, View stretch, Proof, HDR, Clipping, Signal to noise, the Loupe
  and Help.
- **An action** has no ground until the pointer is over it: Undo, Redo,
  and the plus and minus of the headroom. One that cannot be used now is
  dimmed.

Controls a person learns once are icons: Undo, Redo, the pane layouts,
HDR, Clipping, Signal to noise, the Loupe, Help and the tools. Each has a
tooltip with its name and what it does; a pane layout's says what each pane
shows. Words
stay where an icon would not be understood: the picture's name, Open, PSF
Guard, View stretch, Stop and Run tools. The icons are line drawings made
for Studio on a 20 by 20 grid (`studio/app/src/controls/icons.rs`), built into the
program and drawn by GPUI's `svg()` from their text, so the application
needs no asset files. Each icon button has an accessible name and the
button role. In a window narrower than 1300 points the bar leaves out the
words "PSF Studio" beside the mark, so the run's progress keeps its room.

**The tools are a strip down the canvas's left edge**, as layer editors
have them: Pan, Mask brush, Heal, Crop and Protect, one in hand at a time.
A tool acts on the canvas, so it is chosen beside it, and the bar is short
of room. Before, the tools were a row of words in the inspector's Tools
section, below the selected row's controls, and Brush and Protect were
missing unless the selection allowed them. Now a tool that cannot be used
is dimmed, and its tooltip says why: the Mask brush needs a row with a
mask to paint, and Protect a selected Background extraction step.
**The settings of the tool in hand are in a bar above the canvas**, from
the tool strip's edge (`tool_options.rs`): the tool's icon and name, then
Size and Feather for both brushes, Paint or Erase and Opacity for the mask
brush, Source and Copy for the heal brush, and Ratio, Guides, Angle,
Commit crop and Cancel crop for the Crop tool. A tool with no settings
shows what it does. Each setting's tooltip explains it. The bar is always
there, so the canvas keeps its size when the tool changes. Before, these
settings were in the inspector under **Tool in hand**, among the selected
row's controls, and a person could not tell which belonged to the tool.

**The inspector shows the selected row and nothing else.** What belongs to
the row's painted mask is part of the document, so it stays there under
**Painted mask**: Blur, the mask overlay and Undo stroke. With the mask
brush in hand that block is the inspector's first, above the row's other
controls.

**View stretch is a panel that floats under its button**, over the canvas.
The view stretch is a way of looking and no part of the document, so it no
longer replaces the selected row's controls in the inspector. The panel
says it is not saved or exported, and closes with its button, its close
button or Escape.

**Proof's panel floats under the button beside it**, in the same form
(`studio/app/src/canvas/screen_colors.rs`), and opening either closes the other.
The proof is Seiza's `DisplayMapping::for_screen`: the present pass brings
each color inside the picture's output space with the picture's intent, as
the export does, then inside the screen's gamut with the screen's intent.
The picture's intent is saved with it (`Document::output_intent`). The
screen's is this computer's (`canvas.json`).

#### The save mark, the activity mark and the opening note

Two marks follow the picture's name in the top bar, each in a place of its
own so nothing after them moves (`activity.rs`). The save mark is the
server copy's state as an icon, saved, saving or not saved, with the
sentence in its tooltip; a picture on no server has none. The activity
mark is lit while anything is under way (`Studio::busy`: scenes being
built, tiles loading, planes worked out, the picture sampled, a run of the
tools), and its tooltip lists what. While a picture that has just opened
is still being built, a line at the foot of the canvas says so, until
Studio is first idle.

#### Sliders

A slider's row has three columns that line up from row to row
(`slider_row`): its name, the slider, and its value at the right, with
room kept at the end of every row for an eyedropper. A name too long for
its column is cut short, so names are a few words. The edge between each
side pane and the canvas drags to set that pane's width, between 280
points and half the window; both widths are kept in `canvas.json`.

A drag moves a slider with the pointer; with Shift held it moves a tenth
as far and carries on from where the slider is (`sliders.rs`). A slider of
a number over a straight scale (`value_slider`: stretch settings, Tone and
color, the narrowband balance, an adjustment's amount, the HDR knee, the
view stretch) lands on two decimals in a plain drag and on any value in a
fine one, shows a value's decimals beyond two up to four, and turns its
number into a field on a click, where a typed value is placed as typed.
The other sliders (percentages, sizes in pixels, logarithmic scales) have
the fine drag, and their number can be clicked and typed over as well.
Such a slider has no range of its own to place a typed number in, so
Studio finds the position at which the slider's label shows the number
(`sliders::Search`): each end first, to learn which way the number runs,
then halving between them, one position for each drawing of the window.
The value is set to the digits the label shows.

#### The eyedropper

A setting that is a brightness of the picture has an eyedropper button at
the end of its row (`eyedropper.rs`): a generalized hyperbolic stretch's
Symmetry point, Protect below and Protect above, and
the From and To of a mask by brightness. The button arms the pick, the
line above the canvas says so, the next click on the picture sets the
setting, and Escape cancels the pick.

The click reads the picture the step works on, not what a pane shows: the
row before a Stretch step with no view stretch, so an input's first
stretch gets its samples as they are; the picture beneath an adjustment or
a step; or a layer on its own for the layer's own mask by brightness. A
square of five pixels about the click is rendered on the CPU as an export
renders it, and the setting takes the mean brightness. The control socket
has `pick` for the same. While a pick is armed the pointer over the canvas
is a crosshair and the loupe is on, and goes back as it was afterwards. A
Tone curve's eyedropper adds a control point at the brightness clicked.

The canvas holds its tiles as half floats (`R16Float`), about three
significant digits. A steep stretch of faint sky spreads those levels
apart, and a histogram bin that catches one level more than its neighbors
stands up as a spike in a regular pattern, so on such a canvas the counts
are smoothed along the scale (`Histogram::smooth`). **Settings › Canvas ›
Samples** keeps a choice of 32-bit samples in `canvas.json`
(`canvas_settings.rs`) and applies it at once (`Renderer::set_float_tiles`
makes the tiles again): the tiles are then
`R32Float` where the GPU filters that format (`Output::float_tiles`,
`TileSource::tile_float`), at twice the memory, and the histogram is drawn
as counted. On M 27 at one pixel the canvas then read 0.5493, 0.6655,
0.4875 against the CPU renderer's 0.5494, 0.6658, 0.4877. Exports read the
store, which is 32-bit either way.

The histogram of one input, or of one input's layer on its own, draws the
luminance alone (`Histogram::gray`): such a picture goes through three
channels whose values differ in the last bit, so their bars do not
coincide.

#### Which stretch draws a pane

Each pane's label has a marker of the stretch the pane is drawn with
(`StretchShown`):

| Marker | When | Look |
|---|---|---|
| **Document stretch** | Every input the pane draws has a Stretch step at that place, or is under an Output stretch the pane draws | Quiet |
| **View stretch** | No input the pane draws is stretched there, so each is drawn with the view stretch | Lit; click to open the View stretch panel |
| **Document + view stretch** | Some inputs are stretched there and some are not | Lit; click to open the View stretch panel |

A pane that draws no input, such as a mask, has no marker. The marker's
tooltip says how many inputs the view stretch draws and that the view
stretch is not saved or exported.

The control socket has `hover` (the pointer moves to a window point with
no button held, so the control there shows its tooltip) and `resize` (the
window's content takes a size), and the MCP server `studio_hover` and
`studio_resize`, to check tooltips and narrow layouts without a person at
the pointer.

The panes are one size and share one pan and zoom: up to three in a row,
more in two rows. Each pane has a label in its corner and a Pin button that
keeps its place while the selection moves. The label also lists what the
pane leaves out, in a few words: the tools that have not run for the
current edits as “To run: …”, what else the pane does not draw as “Not
drawn: …” with the reason in brackets, and how many parts only an export
draws.

On the canvas, the panes share the uniform buffer, the stretch table and
the mask textures, so the renderer writes and submits each pane in turn
with a viewport and a scissor. The two are the same rectangle for a pane of
its own; for a wipe both scenes are laid out over the whole canvas and each
is cut at the divider. Each pane keeps its own stretch
analyses, because a pane before the background step and a pane after it
stretch different samples.

### The mask overlay

The selected row's mask, or a heal's stroke, can be drawn over the image
in red. **Overlay** under **Painted mask** in the inspector switches it on and off;
picking the mask brush switches it on. Hiding the overlay does not change
the mask. A stroke shows while it is being drawn either way.

### What is built, and what is not

Built in the spike and tried on the Sh2-157 stacks, as RGB and with the
same stacks renamed SII, Ha and OIII: named inputs, the palettes, hue and
saturation per layer, layers that share an input, adjustments for one
layer and for the stack with painted masks and opacity, dragging between
the two, heals of one input, of one layer and of the whole picture, groups
with their own adjustments, clipping, the tree, the row controls, the five
splits, pinning, the mask overlay, shared masks with smoothing and
touch-ups, the two Foraxx palettes, palette input mapping and the list of
color tones. The palettes and masks were tried on real Ha, OIII and SII
stacks of Sh2-157.

One frame draws at most 24 layers, counting each adjustment and both ends
of each group, 15 masks,
16 heals of single layers on at most 4 layers, 8 shared masks, and 8
Finish steps. What
does not fit is listed in the pane's label and is not drawn; nothing is
drawn without its mask. The engine has no such limits, because it renders
a layer at a time.

Not built:

- Groups inside groups, and a group that passes its members through to
  the layers beneath one by one, as Photoshop's default group does.
- Clipping a group to the layer beneath it, and a heal of a group.
- A shared mask on one layer's own adjustment; a layer with both a
  painted and a shared mask; clipping to a layer's shared mask.
- A wide smoothing is drawn from 33 samples in each direction, so at the
  widest settings it is an approximation of a Gaussian.
- A heal copies samples as they were before any heal of the same layer, so
  one heal cannot copy what another healed.
- The adjustment math and the heal are still the spike's shader code,
  standing in for Seiza's. Seiza has no exposure, curves or saturation
  step for display samples yet.

## One rule for where a step goes (2026-12-01)

Asked for on 2026-12-01, from processing SNR G132 with a faint planetary
nebula that BlurXTerminator, run after star removal, shrank as if it were
a star. The fix wanted was a mask on the input's BlurXTerminator step, which
inputs do not have. Looking at why turned up a set of related gaps:

- An input's steps take no mask, and an input takes no adjustment.
- A tool step (Sharpening, Noise reduction, Star removal) can be a layer's
  or a group's own step, but not a step of the stack between layers, as an
  adjustment can.
- Dragging a group's tool onto a member, onto the group's row or into a gap
  changes what it applies to in three different ways, and the marks do not
  say which. Nothing but Undo puts it back where it was added.
- A layer's or group's own adjustment and tool steps have no right-click
  menu.

### Inputs and Combine differ in when steps run, not in what they hold

An input is linear data, one channel, as stacked. Most of its steps need
the whole image or take long: tools, deconvolution, background extraction,
color calibration. Preparing a picture runs them once and keeps the result
in the store; only the stretch, and in some cases the background's
strength, are drawn live. Combine is display values after each input's
stretch, and the compositor draws the whole stack again on every frame,
with each layer's steps, masks and blends.

A mask is a blend between two images. The compositor makes that blend for
a layer's steps on every draw; nothing blends an input's prepared result, so
input steps have none. An adjustment works on display values, which an input
has only after its stretch; a layer's own steps are the only place for one
today. Neither is a rule of the model; each is a missing piece.

### Inputs are layers that are not blended

An input and a layer are the same kind of thing: a source with a chain of
steps. An input's source is a stack; a layer's is an input's result, a
file, a tool's result, or, for a group, what its members make. A layer adds
what an input lacks: a color, a blend, an opacity and a place in the stack.
An input has none of those, and its result is referenced by every layer
that shows it, as a linked layer shows its source.

Making stars is not special to inputs either. Star removal on an input
makes a stars input; on a layer or a group it adds a “Stars it took out”
layer above. Both are a step with two results, the image and the stars,
built twice today. In the model below there is one kind of node, with a
source, steps and an optional blend: inputs are the nodes without a blend
that layers point at, and a step with two results adds a node beside its
own, wherever it runs. The step rule follows from it, and the input-only and
layer-only code paths become one. Decided 2026-12-01: normalize the model this
way, and let any adjustment go anywhere; the tree keeps its sections
(Inputs, Stars and lines, Layers, Finish), which read well, over the one
model. What stays apart is when steps run: an
input starts from linear samples, so its linear steps run when the picture
is prepared, and a change to it reaches every layer that shows it.

### The rule

Steps are of two kinds, by what they work on:

- **Linear steps** work on linear samples, before the stretch: tools,
  deconvolution, background extraction, color calibration, continuum
  subtraction. They run when the picture is prepared.
- **Display steps** work on display values, after the stretch:
  adjustments (Exposure, Curves, Saturation, Green reduction), Tone and
  color, the color mixer and grading, the Tone curve, white balance,
  unsharp mask. The canvas draws them live.

A tool is a linear step on an input, and a display step anywhere in
Combine: on a layer or a group it reads what that layer or group shows, as
it does now, and its result is kept as a late tool's is.

Every step can then sit in each of these places, with an optional mask:

| Place | What it changes | Linear steps | Display steps |
|---|---|---|---|
| An input, before its stretch | The input, wherever it is shown | Yes (now) | No |
| An input, after its stretch | The input, wherever it is shown | No | **New** |
| A layer | That layer only | Tools (now) | Yes (now) |
| A group | What its members make together | Tools (now) | Yes (now) |
| The stack, between layers | Everything beneath it in its group | **New for tools** | Adjustments (now) |
| The picture, Finish | The whole picture | Tools on top (now) | Yes (now) |

Inputs come in groups too: a color group such as red, green and blue
together, or the lines, which a group's star removal already runs on, and
the stars a group's star removal took out (the RGB stars). Asked for on
2026-12-01: these groups take the same layers a group of layers does,
adjustments and tools among them, each with a mask: an adjustment or a tool
in an input group changes what its members make together, before any layer
shows them, as a group's step does among layers. A group's linear step
runs when the picture is prepared, as a color group's tools do now; its
display steps are drawn live.

### Masks on an input's linear steps

A linear step on an input takes the same masks as a layer's step: painted,
by brightness, or shared. Preparing the picture runs the step as now, then
mixes its result with the step's input through the mask:
`result = mix(after, before, mask)`, so where the mask covers, the input
keeps its pixels from before the step. A tool's kept result is the tool's
output before the mask, so changing the mask prepares the picture again
without running the tool. A mask by brightness reads the input's samples
before the step, on the step's own range. The mask is part of the input's
steps in the store's key, as a Background extraction's settings are.
Stars inputs are inputs, so a stars set's tools take masks too.

On the canvas, an input's step row offers the mask brush and the Range
mask controls, as a layer's step does; the painted strokes are in document
pixels, which an input's samples share since the stacks are registered to
the reference. Until the picture is prepared again, the input's pane shows
the result without the new mask, and its label says the mask is not
applied yet.

### Display steps on an input

An input's display steps come after its stretch and apply wherever the
input is shown: the canvas draws them as if each layer showing the input
had them first among its own steps. They are Stretch-stage steps with the
input's band, listed after its Stretch steps, so a document keeps one list
per input in run order. Saturation and the other color steps read the
layer's color, so on an input they are offered only where they make sense
for one channel (Exposure, Curves, Tone curve, unsharp mask).

### Tools between layers

A tool step between layers runs on what the layers beneath it, in its
group, make together, and its result replaces that, as an adjustment
between layers changes it. Its result is kept as a late tool's is, named by
the steps beneath it, so a change above it does not run it again and a
change beneath it does. Seiza's compositor already has `LayerKind::Step` for
a step in the stack; the scene builds its input from the stack beneath,
as for a group's tool.

### Moving steps

Every drag shows where the step will go and what it will change:

- A line in a gap: the step becomes a step of the stack there, changing
  everything beneath it in that group.
- A lit row: the step becomes that layer's or that group's own.
- A note beside the pointer says it in words, such as “R stars only” or
  “every layer beneath, in RGB stars”.
- A drop that changes nothing, such as a group's own step dropped on its
  group, is not marked.

A step keeps its place in its new owner's list by where it is dropped, as an
input's steps now do.

### Choosing what a step applies to (built 2026-12-01)

Asked for on 2026-12-01: "It should be easy to clip to a group, or single
layer, or the whole stack, at each junction and change the association".
A layer's own adjustment or tool, an adjustment layer, and a step layer
such as Tone or a tool layer show **Applies to** in the inspector, with the
places the step can go from where it is:

- **<layer> only**: the own step of the layer it belongs to, or of the
  layer beneath it in its group;
- **All of <group>**: the own step of the group it is in, which changes
  the group's members blended together;
- **Beneath it in <group>**: a layer of that group, which changes the
  members beneath it;
- **Everything beneath**: a layer of the stack in no group, right above the
  outermost group it was in.

Every operation is offered all four (`can_be_own`): asked on 2026-12-01,
"saturation can be dragged into a group in combine, but white balance
doesn't nest like this - why?". A step that reads more than a pixel, such
as white balance, Tone or an output stretch, is drawn over its layer or
its group alone: the scene pushes it inside the group, before the group
ends, as it wraps a layer with such a step in a group of its own. The step keeps its
id, settings, mask and opacity; `Document::set_step_scope` makes each move
from `detach_adjustment` and `attach_adjustment`.

Asked for on 2026-12-01: "Let's fix how we configure adjustments and tools
to be universal… We never had it on inputs and stars". A step of the
inputs shows **Applies to** as well, with the same look and the same
place in the inspector, and the step menu lists every choice but the one
in use for any step (`studio/app/src/controls/scope.rs`). A step's band holds the
choice (`InputScope`, `input_scope.rs`):

| Step | One input | Its group | Every input |
|---|---|---|---|
| Adjustment (Exposure, Curves…) after the stretch | Yes | Color group, or a group's stars (`rgb@stars`) | Yes, stars and lines too |
| Tool, Deconvolution | Yes, stars too | Color group or a group's stars: a tool runs on the inputs combined | Yes: on each input alone, stars too |
| Stretch, Background extraction, others | Their own choice: **Settings for** | No | No |

Decided on 2026-12-01: the stars and lines a tool took out are inputs like
any other, and differ only in where their samples come from. The stars a
star removal took out of a color group's inputs are a group of their own,
named by the group and `@stars`, so a step can apply to all of R, G and B
stars. An adjustment for every input adds to each input's own adjustments,
the stars' among them; it does not give way to an input's own one, as a
shared stretch does.

A star removal can keep parts of what it separates apart from the stars
(2026-12-15): the Seiza star removal model's halos, spikes and galaxies
are the inputs `<input>@halos`, `<input>@spikes` and `<input>@galaxies`
when the step's **Separate halos**, **Separate spikes** or **Separate
galaxies** setting is on. The model's own shares decide the split: the
starless image, the stars and the parts kept apart add back to the input.
A part differs from the stars in two ways. No Linear step runs on it
(`changes_input` is false for `InputName::is_star_part`): a tool or a
deconvolution is made for an image of stars or of sky, and a part is neither.
A Star stretch stretches the stars alone. A part is stretched and scaled as the input it was taken out of
(`InputName::taken_out_of`), and its plane stretched for display is made
as the stars' is. The parts travel beside the stars as `StarParts`
(`star_parts.rs`) through the tool chain and its cache, where each is a
file beside `stars.fits`. A tool that separates nothing returns none, so
only the Seiza model fills them.

What a star removal took out has samples exactly where its stack has, so
`Bands::drawn_together` lists a color's channels by kind: the stacks in
one list, their stars in another, each part in its own. With one list of
them all, every layer of a three-stack color would need a sample of up to
fifteen channels to be drawn, and Seiza's GPU compositor checks at most
eight for a layer. A
list that lacks one of the color's stacks takes a channel of that stack,
so each layer is still drawn only where every stack of its color has a
sample.

**Where things are (2026-12-01 refactor).** A new operation is one entry
in `STEP_OPERATIONS` (`studio/step_defaults.rs`): its name, where a new
step's settings come from, and what a render does for it; its controls and
starting settings are asked by name, and tests fail when either is
missing. What an input's name says, a stack or an input a tool made from
one, is asked through the `InputName` trait (`studio/input_name.rs`); no
code reads the `@stars` or `@line` suffix itself. What a step applies to
is a `StepTarget`, the only such type outside the core crate. Preparing a
store runs each kind of Linear step in a method of `Run`
(`channels.rs`). The scene's tests, star planes and masks are
`scene_tests.rs`, `scene_stars.rs` and `scene_masks.rs`; the inspector's
step controls, inputs and step panel are `inspect_controls.rs`,
`inspect_input.rs` and `inspect_step.rs`; the tree draws every step's row
with `step_row`. A document still keeps a step in three places (a step of the
inputs, a layer's own step, an adjustment layer), and that is kept on
purpose. The place is what the step applies to: an adjustment layer's place
in the stack is the layers beneath it, which no list of steps apart from
the layers can say. One record does hold every step, a `StepRecord`. The
one difference is that an adjustment layer keeps its step's switch,
opacity and mask as the layer's own, so every part that treats layers
alike (the eye, the masks section, clipping, the brush) treats it as a
layer. Moving them onto the step would put a special case in each of
those parts in place of the three that exist. The seam is closed in the
document instead: `set_step_enabled`, `set_step_opacity` and
`step_mask_mut` write to whichever keeps them, and `step_as_applied` reads
the step with the ones in force, so no caller adapts one form to the
other. The format is unchanged. The Linear fit
is still PSF Guard's and belongs in Seiza.

The control socket has `step_targets`, `set_step_target` and
`set_stretch_place`, and `combined` on `set_step` and `add_step`; the MCP
server has `studio_step_targets`, `studio_set_step_target` and
`studio_set_stretch_place`. For linked stretches it has `link_stretches`
and `unlink_stretch`, and `stretch_links` in `state`; the MCP server has
`studio_link_stretches` and `studio_unlink_stretch`. See
[Linked stretches](#linked-stretches). For a Star removal step's
**Removes stars** choice it has `set_star_removal_runs`, and the MCP server has
`studio_set_star_removal_runs`. See
[Star removal before or after the stretch](#star-removal-before-or-after-the-stretch).

**Linear combine (2026-12-01).** A picture's inputs are usually stretched
one by one and then combined. The other order, combining linear inputs and
stretching the result, needed nothing new to draw: an input with no Stretch
step that is on stays linear under an Output stretch.

Until 2026-12-09 that held only for an export. The canvas drew such an
input with the view stretch and then with the Output stretch, and sampled
it that way for a stretch resolved from the picture; and a group's own
Output stretch was drawn nowhere, in the canvas or in a file. See
"The stretch this method is done with".

Two things make it a choice a person can make:

- `Document::set_stretch_after_combining` moves the stretch between the
  two places for a group of layers that shows a whole group of channel
  stacks and nothing else (`stacks_combined_by`). After combining, each
  input's Stretch steps are off and the group has an Output stretch of its
  own; the other way round, the reverse. Steps are turned off, not
  removed, so the choice goes back and forth. The group's inspector has
  it as **Stretch**: **Each input** or **After combining**.
- A **Linear fit** step (`flow_operations::LINEAR_FIT`, band a group of
  stacks, no settings) brings each input of the group to the levels of the
  group's middle input (`fit_reference`: green, or H-alpha). Preparing a
  store runs it on the reference grid (`LinearStep::LinearFit`), and every
  input of the group, the reference too, has a state after it.
  `crate::linear_fit` finds the line by least squares through the means of
  8 by 8 blocks, then again without the blocks far from it. Fitting the
  pixels was tried first and dimmed the fitted channel on a real picture
  (M 27): noise in the channel being fitted flattens a least-squares line.
  The line's gain is the least-squares one. Since 2026-12-10 its offset
  is the one that brings the channel's sky onto the reference's sky
  (`sky_level`: the level under which 2% of the block means lie, raised
  by 2.054 times the blocks' noise, which is measured from the
  differences of neighbouring blocks). See
  [The sky of a fitted line](#the-sky-of-a-fitted-line).
  The fit is PSF Guard's own until it has settled; it belongs in Seiza.

Color calibration adjusts after the fit. It measures red, green and blue
on the stacks, which have their stars, and its gain for a channel is what
that channel's light becomes, as stacked. A Linear fit multiplied the
channel's states from its step on by a gain of its own, so
`RegisteredChannels::scale_channel` multiplies those states by
calibration's gain over the fit's (`fitted_gains`): the fit's gain is
taken back out and its offset, which levels the sky, stays. With both on,
the colors are calibration's. The switch does not add a Linear fit; a
person adds it from **Step**.

**One way to add, scope and show a step (2026-12-01).** A document keeps a
step in three forms: a step of the inputs with a band, a layer's own step,
and an adjustment layer. `StepTarget` (`studio/step_target.rs`) covers all
three: one input, a group of inputs, every input, one layer or group of
layers, or the layers beneath. `Document::add_step` puts a new step where
one of its kind goes; `step_targets` lists where a step can apply, with the
labels a person reads, and `set_step_target` moves it. PSF Studio's menus,
**Applies to**, a step dropped on a layer, and the control socket's
`add_step` and `add_tool` call these, so none of them places a step by its
own rule. The inspector shows a step with one function (`inspect_step`),
whichever form holds it.

An input takes every step a layer takes after its stretch
(`addable_picture_steps`). The scene draws the canvas's own adjustments
(Exposure, Curves, Saturation, Green reduction) as own adjustments of the
entry, and every other one through `push_own_step_layer`, which a layer, a
group of layers, a file layer and an input share: the entry and its steps
are a group, and each step runs over what is in the group before it.

An adjustment for a group of inputs changes each input on its own unless
it is set to work on them combined (`StepRecord::combined`, **Works on** in
the inspector; off for a new step, decided on 2026-12-01 after trying it
always on). Set so, it is drawn once, on what the group's
inputs make together, where a group of layers shows them all and nothing
else (`Document::inputs_shown_together`): the scene pushes it at that
group's end, before the group's own steps, and leaves it out of each
member layer. A color step such as Saturation or
White balance then works on the color image, as a group of layers' own
step does and as a tool on a group of inputs does. Where no such group of
layers is drawn (the layers are apart, another layer shares their group,
or a pane shows one input alone) the adjustment is applied to each input
on its own, as before. The step's inspector says which applies. The tree
shows a shadow of such a step under the group of layers it is drawn on
(`Document::combined_steps_on`, `combined_step_shadows` in the app's
`tree.rs`): a dimmed row that selects the step under its first input, where
its settings are. The shadow is the app's alone and is no `Row` of the
tree.

Linear tools run their passes through one helper (`run_passes` in
`channels.rs`): one input, a group's inputs combined (`color_image`), and
stars. The mix through a step's mask is `keep_covered` for all three, and
a tool on a layer runs its passes through the same `tool_passes`. The
three branches of `prepare` remain, because what each result is kept
under, and whether a tool joins a chain in hand, differ by place.

One table says which stacks go together (`STACK_GROUPS` in
`studio/input_scope.rs`): red, green and blue, and the lines. Nothing else
names an input to decide what it is grouped with: code asks
`input_group_members`, `input_group_of` or `nesting_group`. An input a tool
made from a stack is grouped as its stack is, whatever made it: `rgb@stars`
is the stars of red, green and blue, and `lines@line` the lines with their
continuum subtracted. A group of two members is a group; a tool that runs
on a group's inputs combined repeats the last of two to fill a color
image.

A Star stretch is a step of the stars it stretches (2026-12-01): its band
is one stars input, or a group of stars, whose stars it stretches over one
range so each star keeps its color. Before, the step had no band and
belonged by rule to the stars of red, green and blue; a document read with
such a step gives it the band `rgb@stars`. `star_stretch_step` finds the
step for some stars, an input's own before its group's, and
`star_stretch_members` the stars a step stretches together. The plane of
stretched stars reads those inputs and their stars, however many there
are. **Applies to** on the step chooses one input's stars or the group's;
it is never for every input.

The tree nests a group's inputs as it nests a group's layers
(`nesting_group`, `Row::InputGroup`): the group's row, then each input,
indented. Each input lists every step that runs on it, in the order they
run, the group's and every input's among them, so position always means
run order. A shared step is marked with ⇉ in place of ↳ and says what it
applies to; selecting it under any input selects the one step. An earlier
build listed a group's steps once, above its inputs, which read as if
they ran after each input's stretch. A group of one input in the picture
is not drawn as a group. **Inputs follow their channel cards**, a setting
of PSF Guard's color previews that Studio only keeps, is no row.

**Add input from a file…** in the Inputs section adds stack files to a
picture opened from files (`Studio::add_input_files`). One file that needs
no choice is added at once (`Studio::add_input_file`): the document gets a
Channel stack step and a stretch for the file's channel, and the picture
is prepared again from its files with the new one last, so the reference
stack stays the same. Any other file goes on Setup's list of stack files
(see “One way to add an input” under
[Pictures from light frames](#pictures-from-light-frames-2026-12-08)). A
one-shot-color stack as a new stack, and a picture whose stacks come from
a server, are refused with the reason.

**Stars from another program.** A stack's stars removed elsewhere, such
as by StarXTerminator or StarNet, become the stack's stars input
(`<input>@stars`), as a Studio star removal's would, so every feature for
stars applies to them. `PrepareStack::stars` marks the file; the sources
folder records it (`"stars": true`), and a file named with the word
`stars` is marked by its name (`is_stars_file_name`). `prepare_store`
splits marked files from the stacks and `RegisteredChannels::prepare_on`
takes them as `StarsFile`s: each belongs to the stack of its role, must be
that stack's size, and is placed on the grid with the stack's transform,
so a stars file is the stars of a starless stack from the same run. Two
things follow from that:

- Registration measures the starless stack with its stars added back,
  since a starless frame has too few stars to match.
- A stack with no stars file is put first, so the grid and the plate
  solve come from a stack with stars; a stack named `starless` with no
  stars file goes after the others, and the error explains the pairing.

The stars become a track (`star_tracks`) as a star removal's would, so
steps on stars run on them; their store key is the file's
(`channel_keys` lists them as taken from "the stars file"). **Add input
from a file…** adds one to a picture opened from files;
`take_file_channels` refuses stars of a channel the picture has no input
for, or has stars for already.

A tool or a deconvolution runs on stars as on a stack. Preparing a store
keeps the stars a star removal took out of each channel as a track of
their own from that step on (`RegisteredChannels::prepare`), and a
`LinearStep` with `stars` set runs on those tracks: one set alone, or a
group's combined into one color image. The result is a state of the stars
channel, kept in the store as a stack's states are, so the canvas draws
the stars after it; the stars' store key adds their own steps to what they
were taken from (`channel_keys`). A step on stars placed before the star
removal that takes them out has nothing to run on and is passed over; a
new one goes after that removal (`new_tool_step_index`). A tool or a
deconvolution for every input runs on each stack and on the stars of each,
one at a time; PSF Guard's settings have no place for it, so it stays
Studio's own.

Not built: tools on a line with its continuum subtracted, which preparing
a store makes after the Linear steps, from its input's last state. A tool
on that input comes before the subtraction.

A tool on a layer reads the layer at full strength, without the layer's
mask, clipping, opacity or blend (`late_tools::tool_reads`), since they
decide how the layer joins the picture after the tool. Before, painting the
mask of a layer with a tool, such as an L layer with NoiseXTerminator, made
the tool's result out of date at every stroke, and Studio ran the tool
again after each pause. Results kept before this change are still found for
a layer with no mask that is not clipped.

A mask stroke on any layer beneath a tool on the picture, or beneath a
tool layer, does change that tool's input, so automatic runs also wait
while the mask brush or a gradient is in hand on a row with a mask, or the
heal or protect tool is (`Studio::editing_by_hand`). The tools run once
when the tool is put down or another row is selected. Reported on
2026-12-01 from a server picture: painting an Exposure layer's mask ran
the picture's tool after every pause.

### The step menu

A right click on any step's row (an input's, a layer's, a group's, the
stack's, a Finish step) opens a menu with what the step can do where it is:
turn it off or on, add, edit or remove its mask, move it to its layer, its
group or the stack, duplicate it, and remove it. The menu lists only the
places the rule allows for the step's kind.

### What stays different

A change to a linear step prepares the picture again, keeping the tools'
results; a display step's change is drawn at once. The tree shows the two
kinds apart under an input: the linear steps, the stretch, then the display
steps.

### PSF Guard's web page and the server

The control schema carries the new places and masks, the server renders
them with the shared preparation and scene, and the web page shows an
input's display steps and step masks as it shows a layer's.

### Order to build

1. Masks on an input's linear steps, in preparation and on the canvas.
2. The step menu and the drag marks and notes, over the places that exist.
3. Tools between layers.
4. Display steps on inputs.

## Stretches in Studio (2026-11-25)

An input's stretch is its Stretch steps, in order. Each step holds one of
Seiza's stretches with its settings, in the JSON Seiza reads
(`seiza_stretch::StretchModel`): automatic midtones, median anchor,
masked, generalized hyperbolic (GHS), linear, asinh, asinh by percentiles,
midtones and none. An input may have several, such as an automatic stretch followed
by two GHS steps.

- **The canvas resolves the whole chain through Seiza.** Each stage is
  resolved from the input's samples as the stages before it left them,
  which is what Seiza's stretch stack does, and the chain becomes one
  lookup table per input. Nothing here reimplements a stretch.
- **A Stretch step's controls** choose the stretch and set its settings
  with sliders. “Add another stretch after this one” adds a GHS step for
  the same input.
- **Views.** A row for a Stretch step shows the input after that step and
  the stretches before it, so Before and after compares one stage with
  the next. When an input has several, a pane's label numbers them:
  “Ha · after Stretch 2.”
- A shared mask reads each input through its whole chain.

Not built: the layered stretch, which needs the image and not samples of
it, so only the engine can draw it; a row says so. A GHS slider covers
stretch factors up to 10, where Seiza allows 20.

### One source of starting values for every step (2026-11-29)

Every step takes its starting values from one module of the core crate,
`crates/psf-studio-core/src/studio/step_defaults.rs`. The module answers
three questions for each operation:

- `starting_settings(operation)`: the settings a new step is written
  with, every setting written out.
- `filled_settings(operation, settings)`: a stored step's settings, with
  each setting the step leaves out given the value the step runs with.
- `step_setting(operation, settings, path)`: the value a step runs with
  for one setting. A slider shows this value.

Where Seiza defines a default, the module reads it from Seiza: it builds
Seiza's type, or reads the settings as Seiza's type, and writes the type
back as JSON. The module holds a table only for a value Seiza has no
default for, such as the amount of a Star stretch, and each table says why
it exists. Stretch models keep their own module, `stretch_defaults.rs`,
which the step module calls.

`STEP_OPERATIONS` lists every operation with where its values come from.
A test in the core crate and a test in PSF Studio fail when an operation
PSF Studio adds is not listed.

To add an operation, add it to `STEP_OPERATIONS` and to `fill_for`, and
make new steps with `starting_settings`. Do not write a default in an
inspector, in the canvas or in the code that runs the step.

The module also has the kind a new stretch starts as, which Seiza has no
default for:

- **An input's first Stretch step** starts as Layered, HDR
  (`STARTING_STRETCH_KIND`, `layered-hdr`) with Seiza's values. A new
  document's stretches are changed to it by
  `Document::use_starting_stretch`. In a picture with HDR off the stretch
  reaches no headroom: the canvas runs it with a headroom of 0, so the
  curve rolls off to SDR white, and clamps the result at white.
- **A Stretch step added after another stretch of the same input, and an
  Output stretch,** start as Generalized hyperbolic
  (`STARTING_LATER_STRETCH_KIND`, `ghs`). A layered stretch reads maps of
  the input as stacked, so the canvas draws it only as an input's first
  stretch and never as a stretch of the combined picture.
  `Document::new_stretch_settings(band)` chooses between the two, for the
  inspector's **Add stretch** and the control socket's `add_step`.

The view stretch is not a step and stays Automatic midtones.

Filling never rewrites a stored document. A store's record of the steps
it was prepared with is made from the settings as stored, so a document
saved with settings left out keeps its records.

PSF Guard's web UI reads the same values. It draws a control before it
can ask the server, so it reads them from a file in the frontend,
`static/src/generated/stepDefaults.json`, which `src/web_step_defaults.rs`
writes from the core: the kind a new stretch starts as
(`stretch.starting_kind`), each stretch kind's starting model, deconvolution,
the Star stretch amount, continuum subtraction, background extraction and
each background model, color calibration and the narrowband balance. The
file holds no value of its own. The test
`the_committed_step_defaults_match_the_core` fails when the committed file
differs from the core, and its message gives the command that rewrites the
file:

```bash
PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults
```

The frontend reads the file only through `static/src/api/stepDefaults.ts`.
Its test fails when the web UI offers a stretch kind or a background model
that the file lacks. To give the web UI a new step, add the step's
starting settings to `web_step_defaults()`, rewrite the file, and read the
value through that module. Do not write a starting value in a component.
The server's stretch for a stack with none stored,
`default_linear_config()`, also reads the core's Auto MTF model. That
stretch and the stored default Color setup stay Auto MTF, so pictures that
already exist do not change; only a stretch a person adds starts as
Layered, HDR. PSF Guard's previews and color builds are SDR, so
`StackStretchRequest::config()` runs a Layered, HDR model with a headroom
of 0, as the canvas does with HDR off.

### One control schema for Studio and the web (2026-11-29)

The controls a person sets without a canvas tool are listed once, in
`crates/psf-studio-core/src/studio/controls.rs`. PSF Studio's inspector
and PSF Guard's page for a picture both read it, so a control has one
label and one range.

- `step_controls(operation)` lists an operation's controls, or says why it
  has none (`StepControls::NoControls`). A control has an id, the key path
  of its setting (as `step_setting` takes one), a label, a heading, a kind
  and the conditions it is shown under.
- The kinds are a slider (`min`, `max`, `step`, the decimals and unit its
  value is shown with, whether it moves by ratio, whether it is a
  percentage), a choice (its values and labels) and a switch.
- A control is shown when every one of its conditions holds: another
  control of the step has, or has not, one of some values; a slider is
  above a value; a switch is on; the picture is HDR; the step is its
  input's first Stretch step. A choice can have conditions too: a layered
  stretch is offered only for an input's first Stretch step.
- `layer_controls()`, `opacity_control()`, `picture_controls()` and
  `range_mask_controls()` list a layer's controls, a step's opacity, the
  picture's HDR controls and the numbers of a mask by brightness.
- `shown_controls(operation, settings, context)` gives the controls a step
  shows now, `control_value` the value each shows, and `set_control` the
  step's settings after one is set. `set_control` writes a setting as the
  inspector's sliders write it: a stretch of another kind starts with that
  kind's values, a generalized hyperbolic stretch stays in the order Seiza
  asks for, a Deconvolution step is written whole, and the narrowband
  balance starts with Seiza's values when it is turned on.

The tables PSF Studio's sliders read are in the same file and nowhere
else: `STRETCHES`, `stretch_settings`, `amount_range`, `BALANCE_CONTROLS`,
`DECONVOLUTION_SETTINGS`, `COLOR_STRATEGIES`, `CURVE_CHANNELS`,
`MIXER_GROUPS`, `GRADING_GROUPS`, `HEADROOM`, `HDR_KNEE`, the range mask's
limits, and `PICTURE_STEPS`. `psf-studio-scene` re-exports them under the
names the inspector used, so the inspector's code did not change where it
reads a table. Where Seiza has a table of its own (Tone and color, the
color mixer and grading, the multiscale steps, a tone curve's regions),
the schema is built from Seiza's and holds no copy. Background
extraction's method and model settings come from
`psf_studio_core::background_method`.

No label changed. The inspector's labels that were written in its own
code (Opacity, Blend, Channels, Sky floor, the core compression's Amount,
Threshold and Size, and From, To and Softness) are now read from the
schema, with the same words.

`every_operation_has_controls_or_a_reason_for_none` fails when an
operation of `STEP_OPERATIONS` has neither controls nor a reason, and
`a_new_step_s_values_are_within_their_sliders` when a new step's value is
outside its slider.

The web reads the schema from `static/src/generated/stepControls.json`,
which `src/web_step_defaults.rs` writes from `control_schema()` with the
step defaults file. `the_committed_step_controls_match_the_core` fails
when the committed file differs, and the same command rewrites both:

```bash
PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults
```

The frontend reads the file only through `static/src/api/stepControls.ts`.
The server lists, for each row, the ids of the controls the row shows and
their values; the page draws each from its entry in the file and does not
evaluate the conditions. To give a step a control, add it to
`step_controls`, teach `set_control` how the setting is written if it is
not a plain value at its key path, and rewrite the file. Do not write a
label or a range in the inspector or in a component.

The schema has no color control. A layer's color is set in PSF Studio.

### Output stretches (2026-11-26)

PSF Guard's output stretches stretch the combined picture, after the
layers are blended. Studio draws them as Finish steps, in their place among
the other Finish steps. **Add adjustment › Output stretch**, in the
layers list, adds one, a
generalized hyperbolic stretch to start with, and its controls are those of
an input's Stretch step with one more choice, **Channels**:

- **Linked:** one curve for red, green and blue.
- **Each channel:** a curve resolved for each channel, which neutralizes a
  colored background.
- **Luminance:** one curve for the Rec. 709 luminance; each pixel is scaled
  by one factor, kept in gamut, so its color holds.

These are Seiza's three color strategies. Seiza resolves each stretch; the
canvas draws the result as three rows of the stretch table, and the Finish
pass applies them. The luminance strategy's per-pixel scaling is the only
part the shader does itself, as Seiza's `map_luminance_pixel` does.

A stretch with explicit settings (generalized hyperbolic, linear, asinh,
midtones, PixInsight's histogram transformation, or none) is resolved
without the picture. One that Seiza resolves from the picture's statistics
(automatic midtones, median anchor, asinh by percentiles) needs samples of
the combined picture. The render thread draws an eight-by-eight grid of
128-pixel patches of the combined picture at full resolution into
offscreen targets, up to eight patches per frame as their tiles load, and
reads each frame's patches back with one wait for the GPU. Full resolution matters for the same reason as for an input: a
reduced level's samples are means, and a stretch resolved from them would
clip the shadows in the wrong place. Each output stretch after the first is
resolved from the samples as the stretches before it left them, as Seiza's
stretch stack does.

The picture is sampled again when anything that changes it does: the
store, a layer, a stretch, a mask, a heal, an input's state or the crop.
A refresh that changes no output stretch and no samples reuses the
stretches already resolved, and a sampling no longer needed stops. Until the
new samples are read, the old ones stand in, so the stretch keeps its place
while the picture changes. The first time, the picture shows without the
stretch until the samples arrive.

Limits:

- The samples are of the combined picture before the Finish steps. Curves,
  Saturation and heals placed before an output stretch are left out of
  what that stretch is resolved from.
- A smoothed mask in a patch is blurred within the patch, so near a
  patch's edge it can differ slightly from the canvas. A heal whose source
  lies outside its patch copies nothing there.
- The layered stretch needs the whole image, so the canvas does not draw it
  as an output stretch either.

### Final adjustments, histogram and 16-bit export (2026-11-26)

Asked for: final adjustments of the picture such as a stretch, the tone
and color controls Adobe Camera Raw has around its histogram, and saving
the final picture as FITS or TIFF without leaving 16-bit precision.

**Tone.** A Finish step, **Tone and color**, has Camera Raw's Basic
controls, in its order:

| Control | Range | What it does |
|---|---|---|
| Exposure | −3 to +3 stops | Multiplies the picture by 2^exposure. |
| Contrast | −1 to +1 | An S-curve around the middle, or a flattening one. |
| Highlights | −1 to +1 | Raises or lowers the bright areas' tones, most at two thirds of the way up, keeping the detail in them. |
| Shadows | −1 to +1 | Raises or lowers the dark areas' tones, most at a third of the way up, keeping the detail in them. |
| Whites | −1 to +1 | Moves the white point: up clips more of the brightest tones to white. |
| Blacks | −1 to +1 | Moves the black point: down clips more of the darkest tones to black. |
| Texture | −1 to +1 | Raises or lowers fine detail, over a few pixels. |
| Texture scale | 1 to 12 px | How large the detail is that Texture changes. Starts at 3. |
| Clarity | −1 to +1 | Raises or lowers the contrast of larger structures, most in the midtones. |
| Clarity scale | 8 to 256 px | How large the structure is that Clarity changes. Starts at 48. |
| Dehaze | −1 to +1 | Takes away a gray veil such as sky glow, keeping colored nebulae; negative adds one. |
| Vibrance | −1 to +1 | Saturation that changes muted colors more than vivid ones. |
| Saturation | −1 to +1 | Saturation of every color alike. |

Seiza's `seiza_compose::tone::Tone` does the work, on the canvas and in an
export. Each pixel's luminance changes with its color kept, scaled by one
factor and kept in gamut. Highlights, Shadows, Texture, Clarity and Dehaze
read the pixel's neighborhood, 97 pixels across for the area and 7 for
fine detail, through an edge-preserving base, so a star gets no halo; see
Seiza's compositor design record. Texture scale and Clarity scale change the
size of those two controls' neighborhoods alone. The sizes are in pixels of
the picture, at any zoom.

**HDR.** HDR belongs to the whole picture: the top bar and the Final
picture's inspector have an HDR switch and a Headroom, 0 to 4 stops (2 to
start), and the inspector a Knee, which the document keeps. With HDR on, every stage may be brighter than
SDR white up to the headroom: the stretches, the combined picture and every
Finish step, and every view of the picture shows it so (Seiza's
`Picture::headroom`). HDR is a mode of the picture, not of one stretch:
every input's stretch follows it. Layered, HDR puts the brightest structure
there with its core compression; plain Layered becomes Layered, HDR
without core compression; any other stretch continues above the picture's
knee, three quarters of its output unless the Knee moves it, along Seiza's
`HdrTail`, up to the peak at the band's brightest sample. That brightest
sample is the scale the canvas draws the band with (bands stretched
together share theirs). It is usually far above the 1 of the stretch's
range, which a percentile sets: a tail that ended at that 1 put every
brighter pixel at the peak, flat. On the Iris with automatic midtones,
55 to 86% of a 256-pixel square of the core, by channel, sat at the peak
that way, with no spread between its median and its 99th percentile; with
the tail reaching to the brightest sample, none does. (An earlier note here
gave a quarter to two fifths: that run's switch to automatic midtones had
not taken, and the canvas drew the inputs unstretched.) A lower knee gives the core
more of the headroom: from a knee of 0.75 to 0.35, the core's spread from
its median to its 99th percentile grew from 0.57 to 0.66. While HDR is on,
each Stretch step but Layered, HDR and an input's first GHS step shows the Knee too.

A generalized hyperbolic stretch has HDR settings of its own (Seiza's
`GhsParams::headroom_start` and `headroom_strength`, read by
`HdrTail::resolve`). On an input's first Stretch step, while HDR is on, a
GHS stretch shows them under **HDR** in place of the Knee:

- **Headroom from**, 0 to 1, is a brightness the stretch receives,
  between its Black point (0) and its White point (1), like the Symmetry
  point, so its eyedropper sets it from the picture. Up to that brightness
  the curve is the GHS curve. Above it the curve continues into the headroom
  with the same value and slope, up to the input's brightest sample. Until
  it is set, the stretch leaves at the picture's Knee, and the slider shows
  the brightness where the curve reaches that Knee. Once set, it takes the
  Knee's place for this stretch: the two never both apply. **Use the
  picture's Knee** removes it.
- **Headroom amount**, 0 to 1 (1 to start), is the share of the picture's
  headroom, in stops, that the input's brightest sample reaches: 1 reaches
  the top, 0.5 half of the stops, and at 0 the sample ends at white and
  nothing in the input is brighter than white.

Neither is written until it is set, so a document from before them draws as
it did. They do not apply to a later Stretch step of the input, which
shapes the range up to white, or to a GHS output stretch, which stretches a
picture whose inputs are already in the headroom; those show no sliders for
them. The view stretch has none either. While HDR is off the step shows a
line that the two settings need an HDR picture.

A stretch after an HDR one shapes the range up to white and
keeps what is above it (`TransferStage::BelowWhite`). Tone and color keeps
the headroom, and Exposure and Whites put more there; the **Clipping**
toggle in the top bar marks what reaches the peak (see
[Finding clipped pixels](#finding-clipped-pixels)). A document from when HDR was a switch of the Tone and color step
opens with that step's headroom as the picture's.

Above SDR white a value continues on the extended sRGB curve that macOS's
extended color spaces use, so two stops of headroom peaks at the value
whose light is four times SDR white's, about 1.82. Seiza's `Picture::peak`
gives the picture's peak. The canvas, the histogram and every export clip
values at the peak, so an SDR picture never shows above white, whatever
its blends or Saturation give. Curves shapes the values up to SDR white
and keeps what is above it (Seiza's `contrast_curve`); until 2026-11-28
it clamped at white and flattened an HDR picture's highlights. On an EDR
surface (`p3-extended`, as on a Pro Display XDR or a MacBook Pro's built-in
display) the canvas shows values above 1 brighter than white. Where the
canvas cannot, because its surface is SDR or the window's display does not
show HDR, an HDR picture has **Shown in SDR** beside the **HDR** button and
a note under the HDR controls (`Studio::hdr_warning`): the highlights are
clipped at white on screen and kept in the picture.
Export to a name ending `.avif` writes an HDR AVIF: the picture in linear
Rec. 2020 through the working space's ICC profile, PQ, 10 bits, with its
content light levels. A 32-bit float TIFF keeps the values above 1 as
they are. The histogram of an HDR picture counts clipping at the peak and
gives the share above SDR white apart. Tried on the Cat's Eye (NGC 6543)
from the C925: with Exposure +1.5 and a 2-stop headroom, the AVIF's
brightest light is 808 cd/m², within the 812 cd/m² the headroom allows,
and the float TIFF's brightest value is 1.825.

**Working space.** Studio composes every picture in Rec. 2020's primaries
on the sRGB curve (Seiza's `WorkingSpace::Rec2020`), so no color a display
can show is lost before the picture reaches it: Saturation, Vibrance and
narrowband hues may go past sRGB and Display P3. A layer's color is given
in Display P3, the gamut of the displays Studio is used on, and converted
into the working space by the matrix alone: a layer's color multiplies its
band's stretched values and the layers add, so layers whose colors add up
to white still do, and a calibrated picture keeps its balance. The canvas maps the picture into the surface's
primaries with Seiza's `DISPLAY_SHADER`: sRGB for the `srgb8` surface,
Display P3 for the others. On macOS the attached displays decide the
surface (`output_for` in `studio.rs`): `p3-extended` when one of them
shows HDR, `p3-8` when one shows Display P3, and `srgb8` otherwise;
`--output` chooses it instead. macOS converts the surface's colors for
the display the window is on. The Windows canvas is scRGB, with the picture
mapped into Display P3 or sRGB as the display allows; the Linux canvas is sRGB. A color the display cannot show is desaturated toward
the gray of its own luminance until it fits, so it keeps its luminance and
hue. A TIFF keeps the working space and embeds its ICC profile, which
Studio makes with Little CMS; a PNG is mapped to Display P3 the same way
and embeds that profile; an AVIF is Rec. 2020 already.

**Texture and noise.** Studio measures the picture's noise from its
samples, as the Finish steps before Tone leave them, and gives it to Tone,
so Texture leaves noise alone and raises detail above it. On the Sh2-157
stack, Texture +0.4 raises the sky's noise by 7%. A Finish step with a
mask shows the histogram of its area.

**Histogram.** The top of the inspector always shows a histogram of what
the selected row's pane shows (`Studio::histogram_place`), named in its
title: an input as stacked or after a step, the layers up to a layer, the
combined picture, the picture after a step, or the final picture. A mask
has none. It is red, green, blue and luminance, with the share of pixels
clipped to black and to white. A click on the chart changes its scale
between linear and logarithmic; a logarithmic scale draws each bar by the
logarithm of its count (`histogram::bar_height`), so the few bright pixels
of a mostly dark picture show beside the sky. While the pointer is over
the chart a larger one floats over the canvas beside the inspector
(`histogram_popover`): the same counts in four times as many bins, with a
scale along the bottom, the median and mean luminance, the clipped shares
and how many pixels were counted. Until
2026-11-28 the histogram was of the final picture only, and shown only
for the Final picture, a Tone step and an output stretch.
The render thread samples that place on the GPU, every step
drawn as the canvas draws it, at the same full-resolution patches the
combined picture is sampled at, and Studio only counts the samples. It
used to work the Finish steps out again on the CPU, which took about a
second on the main thread for each slider move; counting now takes a few
milliseconds. The render thread draws up to 8 patches between frames and
copies them to a buffer it maps without waiting; it takes the samples on a
later frame, once the GPU has finished. All patches of one sampling share
one upload of the scene's tables and masks. On the Cat's Eye each call
takes about 8 ms on the render thread, down from about 64 ms when every
patch uploaded them again and the thread waited for the copy. Set
`PSF_STUDIO_TIMING` to print where an edit's time goes.

**The tile cache keeps what a frame needs.** The GPU keeps at most 2 GB of
tiles. A tile takes 0.5 MB for each band at 16 bits and 1 MB at 32 bits, so
a picture with 30 bands on a 32-bit canvas has room for 68 tiles, fewer
than a large window shows with the ring of tiles around it. Until
2026-11-29 the cache dropped any tile not drawn in the current frame when
it was over its budget, including tiles the same frame had asked for. The
ring was then loaded and dropped without end, and a sampling whose tiles
were dropped before it drew them took a minute or never completed: the
activity mark listed a changing number of tiles loading and "sampling the
picture for the histogram". `studio/render/src/plan.rs` now sorts each
frame's tiles:

- The cache never drops a tile the frame needs: the visible tiles, their
  coarser fallback, the tiles a sampling holds and the preview's. They may
  take the cache over its budget. A sampling holds the tiles of the next
  patches it reads, 16 at most, until it has drawn them.
- The ring past the view's edge is loaded only while the needed tiles
  leave room for it in the budget, and is the last thing dropped.
- Every other tile is dropped first, least recently drawn first.

The activity mark lists the tiles still loading by what waits for them: the
canvas, the sampling of the picture, the histogram, the loupe or a preview.
While the histogram waits, its line and the inspector show how many patches
are read, or that the canvas is not drawing. Set `PSF_STUDIO_TILE_CACHE_MB`
to try the canvas with a smaller cache.

**Scenes off the UI thread.** An edit hands a copy of the document to the
scene thread and returns at once. That thread makes each band's stretch
analysis, a layered stretch's maps, Texture's noise measure and the output
stretches resolved from the picture, then writes the scenes for the render
thread to draw. A newer edit replaces one the thread has not started, and
scenes a newer edit replaces before they are written are dropped. On the
Cat's Eye, an analysis takes 60–100 ms on that thread; the UI thread spends
under 0.1 ms per slider move. Export and the parity check still build their
scene on the UI thread, once per click. Each scene records the place it was
built for, and a pane's label names that place, so the label matches the
picture while a newer scene is built; a line under it names the place on
its way (“Drawing OIII · after Processing tools on color…”).

Once the canvas has the scenes, the scene thread lists the planes they
read and wait for, such as a luminance or reduced stars. Listing them
resolves every band's stretch again: 70–180 ms for a picture with four
inputs and seventeen layers. The scene thread reports “building scenes”
until the list is ready, and a newer edit that arrives first skips it.
Until 2026-12-11 the UI thread made this list while it drew the window,
which stopped the window for up to a third of a second when a row was
selected.

A row selected again draws with what it had before, so it is built once.
The UI keeps the last four samplings of the combined picture, and the
scene thread draws with the one whose id the new scenes ask for. A plane
worked out from the whole image that no scene reads any more stays for ten
minutes after it was last read, the most recently read first, as long as
those planes together take no more than 1 GiB. Before, both were dropped
when another row was selected. A layer whose linked stretch reads the
luminance of red, green and blue was then built three times on every
visit, and took about 1.2 s to settle instead of 0.24 s.

The UI takes in what runs off its thread at a tick: built scenes, a
sampling of the picture, a plane worked out. The tick runs every 250 ms,
and at once when one of those has results (`TickWake`). Until 2026-12-11
it ran only at its beat, so a row switch waited about 120 ms for the tick
after its scenes were drawn, and an edit waited too: 40 Tone curve edits
in a row settled in 24.5 s, now in 14.5 s.

A store a tool run prepared opens on a thread of its own as well, with
**Opening the store** in the status line. The canvas shows the picture it
had until the store is open, then the new document and store together. A
store that cannot be opened leaves the picture as it was. The store given
when Studio starts opens before the window appears, in about 260 ms for the
Cat's Eye.

**Export.** **Export** in the Final picture's inspector writes the whole
picture, cropped, at full resolution: TIFF at 16 bits per channel or as
32-bit floats in the working space, PNG at 16 bits in Display P3, AVIF as
HDR, or FITS or XISF as 32-bit floats in the working space, through Seiza's
`seiza_image_io`, which replaces the destination only once the file is
complete.

The canvas cannot make that file. Its tiles hold half floats, about three
significant digits, and so do its stretch tables. An export is rendered by
Seiza's compositor on the CPU, `seiza_compose::render`, from the store's
32-bit samples. That render is the reference the canvas's GPU render
follows; see “Where the code lives”. It works in tiles with a margin wide
enough for mask smoothing and heals, so unlike the canvas's patches it has
no seams. A cropped picture ends at the crop: smoothing and heals near
its edge see the picture reflected there, not the document beyond it,
which the automatic crop leaves out because some input does not cover it.

An export takes nothing from the canvas. `render_document` in
`crates/psf-studio-scene` (`render`) opens the store, builds the scene and
renders it on the export's thread, so an export is the same whatever the
canvas shows and however long the picture has been open. Everything the
picture's steps read of the image is measured from the whole image, on the
CPU:

- Each band's stretch analysis reads an even sample of the band over the
  region every input covers, about 600,000 samples, of which Seiza
  analyses at most 300,000. A layered stretch's maps and the narrowband
  balance read the store's quarter-resolution level.
- The planes worked out from the image (luminance, the fine blur, reduced
  and stretched stars) are worked out before the render: the scene is
  built, the planes it waits for are worked out, and it is built again
  until it waits for none. The render fails with a message when that does
  not settle in eight rounds.
- An Output stretch resolved from the picture reads every pixel of the
  picture beneath it, inside the crop. Seiza analyses at most 300,000
  samples of them, every `n`-th pixel in reading order. Texture's noise is
  Seiza's `luminance_noise` of the same pixels. An Output stretch with
  layers above it reads every pixel of what is beneath it.
- The results of tools after the Linear stage and the files of file
  layers are read from disk. The render runs no tool.

The canvas resolves the same stretches from 64 patches of 128 pixels,
which it reads back from the GPU: fast enough to follow a slider. See
“The canvas corrects itself from the whole picture”.

What the document asks for and the picture does not have is returned by
name: a tool that has not run, a layer whose file is missing, a stretch
Seiza refused. The export ends with “Exported M 27.tif, without Noise
reduction (not run).”, so a file is never silently a different picture.

The same store and the same document give the same samples, bit for bit,
on one computer and one build, with any number of threads: Seiza renders
in tiles whose pixels do not depend on the thread that renders them, and
every measure reads its samples in a fixed order. The crate's tests render
a document twice and with thread pools of one, two and seven threads and
compare the bytes.

Tried on an M 27 picture of 6089 × 4004 pixels (2026-11-29, six inputs,
stretched planes kept in the store): the render takes 6 s, and the file
is identical, sample for sample, to the export of the build before this
change. With an automatic Output stretch and a Tone step with Texture at
0.5 added, it takes 9 s and differs from that build's export by 0.0038 on
average and 0.0085 at the 99.9th percentile, because the stretch and the
noise are now measured from the whole picture.

**The canvas corrects itself from the whole picture.** The canvas keeps
its fast samples while a person edits. Once the picture and its steps
have stayed as they are for 0.7 s, Studio measures the whole picture in
the background (`studio/app/src/canvas/exact_resolve.rs`): the shared crate
renders the picture beneath the steps on the CPU and resolves the same
Output stretches and Texture's noise from every pixel. It then compares
the two:

- two resolutions of a stretch, by the largest difference between what
  they give for 4,096 grays from 0 to 1;
- two measures of the noise, by their difference as a share of the whole
  picture's.

When a stretch differs by more than 1/255, one step of an 8-bit display,
or the noise by more than 10%, the canvas draws with the whole picture's
values. They stay until the sampled picture or a step of the picture
changes, so the canvas does not go back and forth. Otherwise the canvas
keeps what the patches gave and nothing on screen changes. A measure for a
picture that has changed since is stopped. The control socket's
`resolve_parity` reports the last comparison. Not corrected yet: an Output
stretch with layers above it, whose canvas samples are already rendered on
the CPU, at the patches.

A measure belongs to what was measured: the sampled picture, the
picture's steps and the bands' samples. Which rows the panes show is not
part of it, so selecting another row does not render the whole picture
again. Studio keeps the measures of the last four pictures:

- When the panes change, a thread builds their scenes from the patches and
  from the kept measure and compares the two. This takes milliseconds, and
  the activity mark says “comparing the patches with the whole picture's
  measure”.
- Panes compared before, such as a row selected a second time, need no
  thread: the kept comparison stands.
- The whole picture is rendered again only when a pane asks for a resolve
  the kept measure lacks, such as the chain of Output stretches up to a
  step no pane showed before. What that render gives is added to the kept
  measure.
- A picture returned to, as after Undo, is compared with its kept measure.

**A sampling that the GPU does not return stops.** The canvas reads each
sampling's patches back from the GPU. A readback that fails is drawn
again; after three failures in a row, or three waits of 10 s with no
answer, the sampling stops (`Sampled::Failed` in
`studio/render/src/renderer.rs`) and the render thread draws nothing more
for it. The activity mark then reads **Not up to date** with the reason,
the histogram's note says why it is of the picture before the last
change, and the control socket's state lists it in `sampling_failed`. A
change to the picture starts a new sampling.

**More sampled stretches than the sampler keeps.** The scene worker
samples what is beneath each Output stretch that has layers above it, one
sampling at a time, and keeps the last eight samplings for a picture
returned to. The scenes' chains hold the samples a document draws with
now, however many, and the worker asks them first. A document with more
than eight such stretches therefore settles; before, it sampled its first
stretch again once the ninth was done, and never stopped.

The two renders of one picture must agree. Seiza's tests hold its GPU
render to its CPU render. `psf-studio --parity-report <file>` also checks
them on a real store: once the canvas has sampled the picture, it writes
how far Seiza's CPU render of the combined picture is from the canvas's
samples of the same 64 patches. On the Sh2-157 store (six inputs, three
groups, screened stars, a layered stretch) the 3.1 million samples
differed by 9e-5 on average, 4e-4 at the 99.9th percentile and 7e-4 at
most: half-float rounding, since a half float's step at 0.5 is 4.9e-4.

Built and tried on that store: Tone and color with every control, the
histogram following each change, and an export of the whole 6135 × 4038
picture to a 16-bit TIFF of 148.6 MB. With no control that reads a
neighborhood, that export differs from Studio's earlier CPU render by at
most 6 16-bit steps, and by at most one in 99.9% of samples. On that
noisy stack, Texture also raises the sky's noise: the noise is stronger
than the detail Texture leaves alone. Not built: a histogram limited to a
masked step's area; choosing an ICC profile for an export, which holds the
canvas's working-space values without one.

**Where the code lives.** Seiza draws the picture. `seiza-compose` holds
the description of a picture (`Picture`: layers reading inputs through
transfers, masks, heals and Finish steps), its tiled CPU render, and its
GPU render with the shaders. PSF Studio keeps its own view of a document
(`crates/psf-studio-scene/src/canvas.rs`): layers that name a band and a stretch the
document resolves later. Once each band's stretch is known, Studio turns
that view into a Seiza `Picture`, with each stretch as a Seiza transfer.
The canvas (`studio/render`) chooses and uploads tiles, draws each pane
with Seiza's `GpuCompositor`, and applies the display transform as it
presents. An export and the parity report render the same `Picture` with
Seiza's CPU render. Studio has no shaders or CPU render of its own. Until
a Seiza release has `seiza-compose`, Studio's workspace pins Seiza to the
pull request's commit.

**One piece of code builds the picture.** `crates/psf-studio-scene` holds
what turns a document and its tile store into a Seiza `Picture`. PSF
Studio's workspace and PSF Guard's workspace both build the crate, so PSF
Guard's server can render a Studio picture with the code PSF Studio's
export uses. It has:

- the scene a view of a document becomes (`scene`): layers, masks, heals,
  steps, and what is left out by name;
- the Seiza picture a scene becomes (`canvas`);
- a store's bands and their stretches, and the store as the source Seiza's
  CPU render reads (`store_tiles`);
- the planes worked out from the whole image (`derived`);
- each step's settings as Seiza's types (`output_stretch`, `tone_step`,
  `tone_curve_step`, `color_steps`, `multiscale_step`);
- a document rendered from its store on the calling thread, with every
  stretch resolved from the whole image (`render`): what PSF Studio's
  export and PSF Guard's server call;
- the image a late tool takes and the result it leaves (`late_tools`);
- a layer's image file as planes (`file_layers`);
- an export's region, file name, written file and preview (`export`);
- the samples the stretches are resolved from, worked out on the CPU
  (`sampling`);
- the tile pyramid and the source of tiles (`tiles`).

The crate depends on no window toolkit: not GPUI, not a windowing crate,
not `studio/render` and not `studio/color`. Seiza's GPU compositor needs no
window, so the crate's `gpu` feature may turn it on; PSF Studio does, and
PSF Guard builds the crate without it. `scripts/check-studio-scene-deps.sh`
checks the rule.

PSF Studio's app keeps what needs a window or a person: the GPUI panes,
the canvas and its samples read back from the GPU, the threads that build
scenes and work out planes while a person edits, and the ICC profiles a
TIFF and a PNG embed, which `studio/color` builds with Little CMS. The
export's pixels come from `render_document`, and so does the image a late
tool takes.

Three more pieces moved from the app into the shared crates on 2026-11-29,
so PSF Guard's server runs them too:

- `late_tools::run_step` renders the image one late tool takes, runs the
  tool on a tool host (`psf_studio_core::tools::host::ToolHost`: this
  computer's tools in PSF Studio, the server's workers in PSF Guard) and
  keeps the result beside the store. PSF Studio's Run tools calls it for
  each step of `late_tools::to_run`. The app's own `run_step` is gone.
- `export::write_file` writes a rendered picture in each export format,
  one channel for a gray picture where the format has one. The caller
  passes a function that builds a space's ICC profile, or none.
  `export::save_hdr_avif` writes the HDR AVIF, behind the crate's `avif`
  feature, which both programs turn on.
- `prepare::planned_key` in `psf-studio-core` gives the parts of a store's
  key that are known before color calibration runs. It is built from the
  helpers `prepare_store` builds the key with, so the two cannot differ.

A late tool's result is named by what it depends on: the versions of what
renders the tool's image (`SCENE_VERSION` and
`seiza_compose::OUTPUT_VERSION`), the store's key, which says what the
store was prepared from, the document up to the step, and the tool. The
name does not hold the store file's size and modification time, nor what a
file layer records of the computer it was added on: the path of the file it
follows and that file's modification time
(`late_tools::without_machine_paths`). A file layer's content, its SHA-256
and size, stays in the name. So a server's copy of a store and of a
document gives a result the same name.

A tool on a layer of one channel, an input or the stars taken out of one,
is named by that channel alone. In place of the store's whole key it holds
the channel's key from the store's record (`channel_keys`, written by
`prepare_store`): the channel's stack and its steps, with any channel a
shared step reads, color calibration and the baked stretches; the stars'
key stops at their star removal. Of the document, it holds the Linear steps
that change that channel, whose background strength the canvas applies as
it draws, and that channel's stretches, not the other inputs'. So a change
to another input, or a Background extraction after the stars were taken
out, keeps the result. A store with continuum subtraction records no
channel keys, and a tool on any layer of it goes by the store's whole key.
The name made from the whole key (`LateStep::identity_of_whole_store`) is
read too, so a result made before keeps.

A result under one of the three earlier names
(`LateStep::identity_before_versions`, `LateStep::identity_with_paths`,
`LateStep::earlier_identity`) is read only while the two versions are the
ones such results were made at (`late_tools::EARLIER_VERSIONS`). Those
names do not record the versions, so after a release that raises either
version the tool runs again.

The name does not record whether an earlier tool's result or a layer's
file was there when the tool's image was rendered. So `run_step` keeps a
result only of the step's whole input: when the image is without a tool's
result or a layer's file (`Rendered::awaited`), the tool does not run and
the error lists what is missing (`NotRun::Incomplete`). PSF Studio's Run
tools shows that error. PSF Guard's server stops at the first tool it has
no worker for and lists each later tool with the tool it waits for
(`late_tools::unavailable_in_order`).

**One renderer, not two.** PSF Guard's color previews and PSF Studio must
end up drawing a picture the same way. Seiza's `combine_*` functions now
build their pictures with the same compositor, with their output
unchanged. The next step is for PSF Guard, once it moves to a Seiza
release with `seiza-compose`, to render a color preview from its document
(the setup maps to one; see “The default document”) through that
compositor, keyed on `seiza_compose::OUTPUT_VERSION`.

## Processing tools in Studio (2026-11-25, first part)

The tools are the ones PSF Guard's color processing runs: sharpening,
noise reduction and star removal, each by a provider. The providers today
are RC-Astro's BlurXTerminator, NoiseXTerminator and StarXTerminator, and
Seiza's built-in noise model. Each tool is a step of its own in the Linear
stage (see “Each tool is a step”); this section first described one chain
per input in one “Processing tools” step, which documents opened now are
split from.

A tool takes seconds to minutes on a whole stack, so it is not live.
Studio runs the tools when a document's store is prepared, and keeps each
result.

- **Shared step.** `psf_studio_core::tools::chain::apply_chain` runs one
  chain on one linear image, and `tools::host::ToolChain::resolve` fills
  in a chain's settings and cache ids. PSF Guard's color previews call
  the same functions through `color_steps`; their behavior is unchanged. A provider is chosen by its key,
  so a Seiza model and an RC-Astro tool go the same way.
- **Preparing a store.** `psf-guard studio-sources --apply <document>`
  runs the Linear steps that change the inputs in the document's order.
  PSF Guard's own color setups put the tools before the background, as
  the color pipeline runs them.
- **What the store keeps.** Per input: the stack as it came; the input
  after each step that changed it (`<input>@step-<id>`); and the stars a
  star removal kept (`<input>@stars`).
- **Cache.** Each step's result is kept beside the downloaded stacks, so
  a chain that grew by one tool runs only that tool.

Tried on the Sh2-157 stacks on this Mac: BlurXTerminator and
NoiseXTerminator on Ha, OIII and SII, and StarXTerminator on Ha, took 68
seconds in all. StarXTerminator returned no stars image with its default
settings, so the store has no `ha@stars`.

Seiza's noise model, installed with `psf-guard noise-model download`, ran
on the same three stacks through the same step in 87 seconds
(noise-v1-d33 on the GPU through Core ML). Nothing in Studio is particular
to a provider: the chain names `noise-model` where it named `nxt`.

With a store prepared for the document, the canvas shows an input after
each of its steps: selecting a tool step shows the input after that tool,
so Before and after and Wipe compare the input before and after it.

### Choosing and running tools from Studio

Until 2026-11-28 the app ran no tool itself: it started the `psf-guard`
program for the list of tools (`studio-tools`), for preparing a store
(`studio-prepare`) and for one tool on a layer or the picture
(`studio-tool`). It now does each in its own process, and needs no
`psf-guard` program:

- `crates/psf-studio-core/src/tools` holds what both programs run: the
  categories and providers (`steps`), a chain of tools over one image with
  the cache of each step's result (`chain`), deconvolution with its cache
  (`deconvolution`), finding the `rc-astro` program (`rc_astro_program`),
  and what offers and runs the tools (`host`).
- A `ToolHost` gives a provider's schema, or why it cannot run, and runs
  one step. PSF Guard's workers are one host. `LocalHost` is the tools on
  this computer: RC-Astro's through Seiza's `RcAstroCli`, found in
  `PSF_GUARD_RC_ASTRO`, on the `PATH` or in the installers' own folders,
  and any other provider through a `ToolEngine` registered with it. Seiza's
  noise model is listed as not running in Studio until its engine is
  registered.
- On a host, `list_tools` gives the list a person chooses from,
  `HostTools` runs a document's tools while a store is prepared, and
  `run_tool` runs one tool on one image. The `psf-guard` commands of the
  same names print and run the same things on PSF Guard's workers.
- Results are kept where they were, under the picture's sources folder
  (`stack-previews/rc-astro` and `stack-previews/deconvolution`) and under
  the same identities, so a tool that ran through `psf-guard` before is
  not run again.

Studio reads the tool list on a thread when it starts. **Run tools**
saves the document and prepares the store again on a thread of Studio's
(`local_tools::prepare_again`): the stacks the sources folder lists
(`prepare::stacks_of_sources`), the document's tools and deconvolutions
on this computer, then the backgrounds and stretches. **Stop** ends the
tool in hand through the run's cancel signal. A picture opened from files
or a server whose tools this computer cannot run opens with those tools
still to run. Color calibration goes through `studio/app/src/processing/calibrate.rs`
when the store is prepared, with the Color calibration step's settings.
Those settings are part of what a store was prepared with
(`calibration_settings`: nothing for the default, so older stores stay
current): a change marks red, green and blue as not run, and the server
names the store for them (`planned_key`), so either prepares and
calibrates the picture again. The step's inspector shows the controls of
the shared schema (`color_calibration_controls`), as PSF Guard's page does.

In the app:

- An input's controls list one choice per kind of tool: Sharpening, Noise
  reduction and Star removal, each **None** or one of the providers the
  computer has. A tool this computer cannot run is listed with the reason.
- Each chosen tool's settings follow, as sliders and switches from the
  tool's own list.
- Each choice is a tool step of the input, which PSF Guard's settings
  read back as the input's chain (`input_rc_astro`).
- **Run the tools** saves the document, prepares the store again, shows
  the tool and its progress as it goes, and has the canvas draw the new store
  when it ends, without a restart. A note says when the tools have changed
  since the store was prepared.

A tool that ran with the same settings before is not run again: each
step's result is kept beside the stacks.

#### Each tool is a step (2026-11-27)

Every processing tool is a step of its own in the Linear stage, as every
other operation is: Sharpening, Noise reduction and Star removal, each
with a provider and its settings, and the band of an input or of a color
group. A step can be turned off, moved and removed like any other, and an
input can have a tool before the background extraction and another after
it. Until this change an input's tools were one “Processing tools” step
holding a chain, and preparation ran a fixed order (every tool, then
every background), because the store was built from PSF Guard's color
setup, which has that shape. That fixed order is gone.

- **Opening older documents.** A “Processing tools” or “Processing tools
  on color” step is split into one tool step per tool, in its place and in
  the chain's order. The first keeps the old step's id. PSF Guard's color
  tools, which had no band, take the color group they run on.
- **Order.** The up and down arrows on a tool, a
  deconvolution or a background extraction move it past the step before or
  after it in the input's list. A step shared by every input, such as
  Background extraction, moves for every input. A new tool goes after the
  input's tools of an earlier kind, and else before Background extraction.
- **Preparing.** `studio-prepare` reads the document's Linear steps and
  runs each one that is on and changes an input
  (`studio::changes_input`), in order: a tool on its input in the input's
  own frame, a color group's tool on the group's inputs registered and
  combined, a deconvolution, and each Background extraction, fitted with
  one model across the inputs it is for. A step after a background
  extraction takes its input at the step's strength.
- **What the store keeps.** For each input, its plane after each step
  (`<input>@step-<id>`, a background extraction corrected in full), and
  its record lists them in order (`"states"`) with the steps it ran
  (`"program"`, `studio::input_program`).
- **Canvas.** An input is drawn after the last step the view reached that
  the store holds. A background extraction there is blended into the
  state before it by its strength, at once. A step the store was prepared
  without is listed as left out, and the toolbar lists the inputs Run
  tools would update. A store prepared before this change keeps its
  `@tools` and `@background` planes, which stand for every tool step and
  for the background extraction.
- **Cache.** Tool steps that follow one another in a chain's order on one
  input (sharpening, then noise reduction, then star removal) run as one
  chain, so each tool's result is kept by the chain so far, as PSF Guard
  keeps a chain's. A tool after another kind of step is kept by that
  step's result. So a store prepared again from an older document finds
  every tool's result it ran before.
- **PSF Guard's settings.** An input's tool steps read back as its chain
  and a color group's as the color tools, one of each kind, in the
  document's order; PSF Guard runs them before the background. A color
  group's star removal stays Studio's.

#### Tools on a layer or the picture (2026-11-27)

A tool step can go anywhere, not only in the Linear stage. **Run a tool on
this** on a layer adds one among the layer's own steps, and **Add tool** in
the Finish stage adds one to the picture; `studio_add_step` does either.
Such a step runs on what Studio draws there:

- **What it runs on.** A layer's tool runs on the layer alone, in gray, as
  its stretch and its own steps before the tool leave it. A Finish tool
  runs on the picture as the layers and the Finish steps before it leave
  it, in the working space.
- **Running.** **Run tools** prepares the store first when an input's steps
  changed, then runs these steps in order, each layer's first, then the
  Finish steps: it renders the step's image at full resolution with
  Seiza's CPU render, as an export does, and runs the tool on it on this
  computer (with the shifted second pass when asked). The
  results are kept in `<store>.late/`, named by a digest of the store's
  version, the document up to the step and the tool, so an edit after the
  step keeps the result and an edit before it asks for a new one. A
  later step's image is rendered with the earlier steps' results.
- **Drawing.** A layer whose tool has run is drawn from the result, which
  holds its stretch and its own steps before the tool; its steps after
  the tool apply on it. A Finish tool that has run replaces the picture
  before it: the canvas draws the result, a channel at a time in the
  working space, and the Finish steps after it. A step that has not run
  for the document as it is, is left out and listed in the pane, and the
  toolbar lists it under “Tools to run”.
- **Opacity and masks.** A layer's own tool with an Opacity below 100%, a
  painted mask or a **Mask by brightness** is mixed with the layer as it
  was before the tool. The scene draws the two as a group in the layer's
  place: the layer before the tool with its earlier own steps, then the
  tool's result over it with a normal blend at the step's opacity and
  behind the step's mask, and the group ends with the layer's opacity,
  blend and masks. Moving the opacity or painting the mask needs no new
  run, since the result's name does not include them. Seiza's groups nest
  five deep and a document's four, so the group fits around any layer. A
  group is not healed, so a heal of the layer after the tool heals both
  members, which are then mixed as before. A document written before
  tools were layers has its Finish steps turned into layers as it opens
  (`adopt_adjustment_layers`), so a tool on the picture always has a
  layer's opacity and mask.
- **A heal's opacity.** A heal of one layer or of an input copies as much
  as its stroke's mask covers, so its Opacity is the strength its stroke
  is painted at: half heals by half.
- **New images.** A star removal's stars are a new image. In the Linear
  stage they become an input, “Ha stars”, with a layer of their own. On a
  layer or the picture they are kept beside the result and screened back
  right after the step: the tree shows them as “Stars it took out” under
  the step, with a switch that leaves them out, so the steps after it work
  on a starless picture.
- **HDR.** The tools clip at 1, so an image of an HDR picture goes to them
  scaled into 0 to 1 by its brightest sample and comes back at its own
  scale; NoiseXTerminator on one channel of the Iris reaching 1.2 came back
  at 1.0 before this.
- **Memory.** Each result is held whole, with its pyramid: about 0.3 GB a
  channel for the Iris.
- **Tried** on a copy of the Iris through `psf-studio-mcp`: Noise reduction
  and Star removal on the picture ran in 48 s; the sky's 99th percentile
  went from 0.46 to 0.43 with the stars added back and 0.15 without them,
  and the switch runs nothing again. Noise reduction on the luminance
  layer then flagged it and the two Finish steps after it, and the three
  ran in 70 s. Found on the way: a result read before its stars file was
  written showed no stars (`studio-tool` now writes the stars first), and
  results read before a deferred store opened were dropped and not read
  again.

Still open: a layer's result follows changes to that layer's opacity and
blend, which do not change what the tool ran on.

#### Steps on the picture are adjustment layers (2026-11-27)

A Finish step was a step on the whole picture after every layer. It is now
an adjustment layer like Exposure or Curves, which changes the layers
beneath it and can be dragged anywhere in the stack:

- **The model.** `LayerSource::Adjust { step }` is an adjustment layer
  that holds one step: Exposure, Curves and Saturation as before, and also
  an output stretch, Tone and color, a heal or a tool. The layer's
  visibility, opacity and mask are the step's switch, opacity and mask;
  `set_step_enabled`, `set_step_opacity` and `clear_step_mask` change the
  layer for such a step. `Document::add_picture_step` adds one on top, and
  a star removal also gets a layer above it, “Stars it took out”
  (`LayerSource::Step`), with the screen blend. The old adjustment layer,
  which held an operation's name and settings, is still read.
- **Documents from before.** On open, each Finish step becomes an
  adjustment layer on top, in order, with its switch, opacity and mask; a
  star removal's “stars shown” becomes its stars layer's visibility. The
  ids are derived from the step's, so opening a document twice gives the
  same layers. A new document's output stretches, Curves and Saturation
  are layers too, so the Finish stage is empty; the tree shows it only
  for a document that still has Finish steps.
- **Drawing.** Seiza's picture has `LayerKind::Step`, a Finish step in the
  stack. The CPU render blends the layers up to each such step and
  applies it over the area it reads; steps on top of the stack draw
  exactly as Finish steps. The canvas gives Seiza the steps on top of the
  stack as Finish steps, and the others as step layers. The GPU applies a
  step layer that maps each pixel alone inside the layer pass. A heal or
  Tone's local contrast beneath other layers ends a stage: the GPU draws
  the layers beneath it to a texture, the step reads it around each pixel,
  and the layers above start from what the step made. Inside a group the
  step works on the group's members alone. A heal with a mask of its layer
  is listed as not drawn.
- **Healing blemishes.** The Heal tool has two choices beside the brush's
  Size and Feather.
  - **Source** is where a stroke copies from. With **Automatic**, Seiza's
    `heal::find_source` chooses for each stroke: among places near the
    stroke and clear of it, the one whose surroundings are most like the
    stroke's and whose own area holds nothing that stands out, such as a
    star. **Pick a point**, or an Option-click, sets the source on the
    picture; later strokes copy from the same distance and direction, and
    a second outline at the pointer shows where.
  - **Copy** is **Matched** or **Exact**. Matched adds what Seiza's
    `heal::fit_match` measures between the ring around the stroke and the
    ring around its source: a surface along the stroke, so the copy keeps
    the source's grain and takes the brightness and color of the place it
    heals all along it. Pixels far from the fit, such as a star in either
    ring, are left out of it. Exact copies the source as it is, as a clone
    brush does.

  The source and the match are found on the picture the heal reads,
  rendered on the CPU around the stroke when the stroke is made, and are
  stored with the step (`offset` and `matched`). The search renders at
  most 1.2 million pixels, so a wide brush is searched nearer the stroke,
  and a brush too wide for that copies from three radii to the side. A selected heal's
  inspector has the same choices: **Choose again** has Seiza choose its
  source, **Pick a point** sets it by a click on the picture (the place
  the start of the stroke copies from), and **Matched** or **Exact**
  changes its copy; each measures the match again on the picture beneath
  that heal. A heal saved before this has one brightness for its whole
  stroke and is drawn as before. A heal of an input copies the stacked
  samples, which Studio does not measure: its source is three radii to
  the side unless one is picked, and its copy is exact.

  A heal goes where the selection is: on an input, on a layer alone (a stars
  layer's heals fix its stars inside its group, before they are screened
  over the picture), right above a selected adjustment layer as a Heal
  layer on the picture as that layer leaves it (above Star removal, it
  heals the starless picture beneath the stars), or on top of the picture.
  The control server's `heal` method and `studio_heal` paint the same
  stroke, and `set_heal` and `studio_set_heal` change a heal's source and
  copy. Tried on the Iris copy, a stroke 800 pixels long across the
  nebula: copied exactly from 90 pixels down it showed as a dark band;
  matched, the band's brightness followed the picture along the stroke;
  with the automatic source (50 pixels down) the stroke was hard to find.
  At eight pixels on matched heals the canvas and Seiza's CPU render
  agreed within 0.0015. Also tried on the Iris copy: a heal on the stars layer took a star
  out (the square's brightest red from 0.91 to the next star's 0.86), and
  a heal above Star removal changed the starless picture only; the parity
  check gave the same figures with both heals as with none.
- **Checked** on a copy of the Iris with a heal beneath the stars layer:
  Studio's parity check (Seiza's CPU render against the canvas's patches)
  gave the same figures with the heal shown and hidden (mean 6.2e-5,
  99.9th percentile 8.5e-4). A heal whose source is outside a 128-pixel
  patch reads pixels the patch does not draw, so the check differs there
  (99.9th percentile 3.2e-2); a full view of the canvas draws the
  source, as it does for a heal on top.
- **Output stretches.** The stretches are resolved in the order the
  picture is made, from samples of the combined picture without the
  stretches that read them. A stretch beneath other layers is resolved
  from the same samples, which include the layers above it.
- **Tools.** A tool layer runs on the stack beneath it, rendered at full
  resolution (`LateOn::Beneath`); its result's name follows those layers
  only. At full opacity with no mask the result covers every layer
  beneath; otherwise it is blended over them as a group with the layer's
  opacity and mask. A tool in a group is listed as not drawn.
- **Editing.** Selecting such a layer shows the step's controls, the
  histogram of the picture as the layer leaves it (of the masked area when
  the layer has a painted mask) and the layer's mask. The layers list has
  one row of menus after **Add**: **Part**, **Layer**, **Adjustment** and
  **Tool**, with **Recipe** at the end of the heading over them; the open
  menu's choices are listed under the row. **Adjustment** and **Tool** add
  another such layer right above the selected layer, or on top of every
  layer when no layer is selected; **Layer** puts a layer that shows an
  input into the selected part. Each layer's row ends in an eye that shows
  or hides it. A right click on a layer's row opens a menu at the pointer
  (`layer_menu_popup`): Hide or Show, Move up, Move down, and Remove, or
  for a group Ungroup and Delete group and its layers. While a layer is
  dragged over another layer's row, a line marks the gap above or below
  that row where it would go (`drop_place`); the row itself lights only
  when the drop goes into it, as a group's member or a layer's own
  adjustment. The picture's own rows, Combined and Final
  picture, follow the masks under a rule and the heading **Picture**. Dragging Exposure, Curves, Saturation
  or a tool onto a layer makes it that layer's own; any other step layer
  moves like a layer.

### Stars

When a star removal keeps the stars it took out (StarXTerminator's
“Generate Star Image”), the store holds them as `<input>@stars`. Studio
lists them as an input of their own, “Ha stars”, and adds a layer for
them on top with the screen blend, which puts stars back onto a starless
picture.

- The stars are stretched as their input is, from the input's own
  analysis, so the two go back together. Stretched on their own, a stars
  image is almost all background and the stretch blows it up.
- A palette leaves a stars layer where it is.
- PSF Guard's settings have no place for a stars input, so it stays out
  of them.

#### A stretch of their own, and star reduction (2026-11-27)

**Stars in the headroom (2026-12-01).** In an HDR picture the Star stretch
has two more settings, `headroom_from` and `headroom_amount`
(`star_hdr`). The star curve is Seiza's RGB star stretch, which is
PixInsight's histogram transformation with its midtones at
`1 / (1 + 3^amount)`. A star the curve draws brighter than Headroom from
(0.1 to 0.95, the picture's Knee until set) takes more light: its light on
the extended sRGB curve is multiplied by `2^(stops · s)`, with `stops`
Headroom amount times the picture's headroom and `s` rising smoothly from 0
at Headroom from to 1 a quarter of the brightness range above it
(`star_curve`). The value and slope stay continuous at the start, and a
value above the peak is held there. A first version continued the curve
along Seiza's `HdrTail` to the peak at the brightest star; on M 27 that
took almost no star above white, since one bright star set the scale and
typical stars sit near 0.5 at a Star stretch of 5. Headroom amount is 0
until set, so a picture made before keeps its stars at white. The plane of
stretched stars carries both in its key (`DerivedKind::StretchedStars::hdr`)
and its scale is the peak.

**Headroom outside HDR (2026-12-02).** The user asked for the same
vibrant star color in an SDR picture: "we also want to allow vibrant color
in stars like blues by giving them headroom". The two settings now show
under **Headroom** in any picture. An SDR picture has no headroom of its
own, so its stars rise by Headroom amount times `DEFAULT_HEADROOM` (2
stops), exactly as in an HDR picture, and the plane then brings them back
under white (`DerivedKind::StretchedStars::under_white`): the brightest of
a pixel's stretched channels follows `seiza_compose::roll_off::RollOff`
from Headroom from, and the pixel's other channels are scaled by the same
factor. The star curve alone draws a bright star's channels all near
white. With the headroom each channel rises by its own brightness, so they
are further apart above white, and the scaling keeps that difference. The
plane's scale is 1 and nothing in it reaches white.

This is done in the plane and not left to the picture's **Above white**
roll-off, because a stars layer that blends with Screen is held to the
picture's peak when it is blended. With Headroom amount above 0 the plane
holds the stretched stars, so the curve is not drawn live.

A stars input can have a stretch of its own: in the stars input's
inspector, **Stretch on their own** copies its input's Stretch step for
`<input>@stars`, and **Follow the input's stretch** removes it again.

**Star reduction** on a stars layer, or on a group of stars layers such as
RGB stars, makes the stars smaller with Seiza's star reduction, as PSF
Guard's RGB star reduction does: `StarPatches` finds each star on the
brightest of the group's stars inputs, and each star is drawn again
smaller about its center, up to half its size at 100%, from its own
samples. Every input uses the same stars, so they keep their colors.
Bright cores are dimmed more than faint stars, and the faintest stars fade
out. A layer's own amount, above 0%, is used in place of its group's.

The reduced stars are planes worked out from the whole image at the
amount set, as the luminance of a layered stretch is. While the plane for
a new amount is worked out, the canvas draws the plane of the nearest
amount it has, or the stars unreduced if it has none. Stars under the
star stretch are reduced after it. Linear stars are found on their
brightest input stretched as Seiza's star stretch does by default, so the
star floor is set where stars show. A stars layer whose background
correction is blended in cannot be reduced too, and its pane says so.

**Catalog color** on a layer of one input's stars draws each star in the
color the Gaia catalog measured for it. The stars of one input, such as
`ha@stars`, have one channel and no color of their own. Set the layer's
color to white, then raise Catalog color: 0 leaves the stars as they are, 1
is the measured color, and up to 2 strengthens it. **Changes** chooses what
the color does to each star:

- **Hue**, the default: each star keeps its brightness. A red star's red
  rises above its value in the input, and its green and blue fall.
- **Hue and brightness**: each star keeps its brightest channel and loses
  some of the others' light, so a red or blue star is darker than a white
  one. On the Heart of the Soul, a field reddened by dust, half as many star
  pixels stayed above mid-gray at Catalog color 1.

Seiza works the colors out (`StarTints`). `StarPatches::find_linear` finds
the stars on the input as the store holds it, and each Gaia star on the
picture is matched to the star within 2 pixels of it. A star's color is what
a camera with Chroma red, green and blue filters on an IMX571, calibrated
to draw a star like the Sun white, records of a star of that Gaia BP − RP,
with the brightest channel at 1. Where two Gaia stars share one blended
star, each part takes the color of the nearer one. The catalog lists stars
to magnitude 15; a fainter star takes the median color of the listed stars,
so the faint stars of a reddened field are not white beside the bright ones.

The colors are three planes of multipliers worked out from the whole image
at the amount and change set (`DerivedKind::StarTint`), 1 outside the
stars. With Hue, Seiza divides each tint by its luminance in Rec. 2020, the
working space (`TintChange::Hue`), so its multipliers go above 1. Canvas
tiles hold 0 to 1, and the canvas and the renderer read a plane alike only
over a scale of 1, so a Hue plane holds its multipliers divided by 8
(`star_tint_range`) and the scene multiplies them back through the layer's
color. The scene multiplies
the planes over the layer and its adjustments in the layer's own group,
before the layer's own steps. While the planes for a new amount are worked
out, the canvas draws the planes of the nearest amount it has with the same
change. The color says nothing of how bright a star is in broadband light,
which a narrowband input does not record: with Hue the stars keep the
brightness and size they have in the input.

Catalog color needs the plate solve the picture's sources folder keeps and
the Gaia photometry catalog. Run tools solves the first stack when a layer
has a Catalog color. Without the solve or the catalog the layer is drawn
without the colors, and Studio reports that the stars' catalog color
could not be worked out. A layer whose tool is mixed with the layer before
it, or one nested as deep as Seiza's groups go, is drawn without the colors
too.

An earlier version blended each star toward a one-pixel cross erosion.
On the Iris at a star stretch of 8, that dimmed small stars without making
the bright ones smaller, and turned stars grey: the colour of a strongly
stretched star is in its glow, and its core is white.

#### Star removal on a color group (2026-11-25)

Star removal runs on each input alone, or on a color group together:
red, green and blue, or the narrowband lines SII, Ha and OIII. The
person chooses. In the Tools block of an input with a star removal tool,
**Run on** offers **This input** or the group's inputs together. The
choice moves the tool and its settings between each input's Processing
tools step and one step for the group.

- The group's step is a Star removal step with the group's band, `rgb` or
  `lines`.
- When the store is prepared, the group's step runs where it is in the
  document: the group's registered inputs, as the steps before it left
  them, are combined into one color image, the tool runs on it, and the
  result is split back into each input's plane after the step and its
  `@stars`. A group of two inputs repeats the last one to make three
  channels. The steps after it on those inputs run on the reference
  grid.
- PSF Guard refuses star removal among its color tools (“Star removal runs
  on channel stacks, not on the color channels together”), so the group
  steps stay out of the exported color setup. A setup exported from such a
  document has no star removal.
- The cache key of a group's result includes each input's stack and the
  last tool that ran on it, so a change to an input's own tools runs the
  group's tools again.

### Tried

On the Sh2-157 stacks on this Mac:

- BlurXTerminator and NoiseXTerminator on Ha, OIII and SII, and
  StarXTerminator on Ha, from the command: 68 seconds in all.
- Seiza's noise model, installed with `psf-guard noise-model download`,
  on the same three stacks through the same step: 87 seconds
  (noise-v1-d33 on the GPU through Core ML). Nothing in Studio is
  particular to a provider: the chain names `noise-model` where it named
  `nxt`.
- From the app: StarXTerminator chosen for Ha with its star image
  switched on, then **Run the tools**. The store was prepared again in 15
  seconds, and the canvas took it and listed “Ha stars” as an input and a
  layer.

### Not built yet

- The narrowband star steps, which run after the channels are resampled
  and normalized together, which Studio's preparation does not do yet.
  PSF Guard's color tools (`color_rc_astro`) now run as color group tool
  steps.
- A run cannot be stopped from the app, and a second cannot be queued.
- The app saves the document only when the tools are run.

## Setup and workspace: one flow for every kind of picture (2026-11-25)

Partly built in the spike; “What is built” lists which parts. The tree, palettes, groups, masks and tools above
serve one narrowband picture well. They do not yet make these easy to set
up or to change:

- narrowband alone;
- narrowband blended into RGB, such as Ha into red;
- narrowband with its continuum subtracted;
- a narrowband nebula with RGB stars;
- RGB, LRGB, and HaLRGB.

All five answer the same two questions: what is each input for, and how do
the results combine. The flow asks those two questions directly.

### Parts

A picture is made of a few **parts**. A part is a group in the Combine
stage, with a name, the inputs that feed it, a palette for them, and a
blend onto the parts beneath:

| Part | Fed by | Blends |
|---|---|---|
| Nebula | starless narrowband inputs, by a narrowband palette | first |
| Color | R, G, B, by the RGB palette | first |
| Luminance | L, or L with some Ha | luminance |
| Stars | the stars of R, G, B (or of the narrowband inputs) | screen |
| Line into color | Ha into red, OIII into green and blue | lighten or add, by an amount |

A part is nothing new in the document: it is a group, its layers and its
shared masks. A person who never opens Setup can build the same thing by
hand.

### Nothing locks

A recipe and a part are ways to start, not a flow a document must stay in.
The rules that keep it so:

- **Setup is part of the workspace, not a page.** A separate Setup page
  was built first and dropped the same day: it hid the tree, so a person
  lost sight of what they were building. What goes where is shown in the
  tree and the inspector, and since 2026-11-27 also in Setup, a row of the
  tree's pane (fixed at its foot since 2026-11-29), which covers the
  canvas but leaves the tree in view.
- **Routes are read from the layers.** Where an input goes is read from
  the layers as they are (`Document::routes`), however they were made.
  No plan is stored beside them, so there is no state in which a document
  has “left” its recipe.
- **Any input goes into any part.** “Add to” in an input's controls, or
  “Add layer” in a part's, adds one layer that shows the input, in the input's
  usual hue, on top of that part's layers. Nothing else changes. Ha joins
  the Color part of an LRGB picture this way, and NII joins a narrowband
  nebula.
- **A palette replaces only the layers it made.** Each of those layers
  records its slot. A layer a person added beside them stays when the
  palette, or the input of one of its slots, changes.
- **Each part has its own palette and masks.** Two parts may use the same
  palette with different inputs; a Foraxx mask belongs to the part whose
  palette made it.
- **A recipe replaces only when asked.** “Recipe” over the layers replaces the
  layers that show inputs, and the groups; adjustment layers stay. It is
  never applied again on its own.
- **No kind is checked later.** A part's kind decides what it starts
  with. After that it is a group: its blend, layers, palette and order
  are free, and a part may hold layers no recipe would put there.

### Setup: what goes where

As first proposed, Setup was a page of its own with three things. It is
now part of the workspace (see “Nothing locks”); the three things remain:

1. **Recipes.** The stock setups that fit the inputs the document has,
   each with a small picture of its parts: Narrowband; Narrowband with RGB
   stars; Narrowband into RGB; RGB; LRGB; HaLRGB. One click fills in the
   rest of the page. “Subtract continuum” is a switch on any recipe that
   has both a line and a broadband input, not a recipe of its own.
2. **The routing table.** One row per input. Each row says which tools
   run on the input and what the input feeds: “Ha → Nebula, as green”,
   “R → Stars, as red; continuum for Ha and SII”, “L → Luminance”. A
   destination is added, changed or removed in place. This table is the
   answer to “what goes where”, and it is the same table whichever recipe
   filled it.
3. **The parts.** One card per part: its palette, its tones, its blend and
   amount, and its order. Reordering the cards reorders the groups.

Changing Setup remakes the layers and masks it made, and keeps a person's
tweaks to them, as giving a palette slot another input does today.

### Inputs made from inputs

Two things a recipe needs are inputs computed from other inputs:

- **Stars and starless**, from a star removal. Built: the stars of an
  input are an input of their own.
- **A line with its continuum subtracted**, such as Ha minus a share of
  R. PSF Guard has this as its emission step.

Both are listed under the input they come from, and are routed like any
input.

### Workspace: breaking the steps apart

The workspace is the tree as it is, with the Combine stage grouped by
part. Everything Setup made is ordinary layers, masks and steps there, so
“manually breaking apart the steps” needs no conversion: a person opens
the part and edits it.

What changes is who keeps a part up to date:

- A part Setup made **follows Setup**. Tones, opacity, adjustments, mask
  reach and touch-ups are a person's tweaks and are kept when Setup
  remakes the part.
- Changing a part's structure in the workspace (adding, removing or
  reordering its layers, or giving a mask other inputs) makes the part
  **edited by hand**. Setup then shows it as such, stops remaking it, and
  offers **Reset to the recipe**.

So Setup is the fast way in and stays useful after tweaks, and nothing a
person builds by hand is overwritten.

### Seeing how it combines

- The Setup page's routing table and part cards are the summary.
- In the workspace, selecting a part shows it alone or the picture up to
  it, as a group does today. The Input and picture split shows an input
  beside the part it feeds.

### Layout of the controls

The spike's right pane grew one row of text buttons at a time, and reads
as a scatter of buttons. The controls follow these rules from here on:

- **Sections that fold.** A row's controls are a few named sections
  (for a layer: Source, Color, Blend, Mask, Adjustments). Each folds, and
  the pane remembers which are open per kind of row. The section a person
  most likely came for is open; the rest are closed.
- **One control per decision, of the right kind.** A choice between two
  or three things is one segmented control, not separate buttons. A
  choice from a longer list (blend mode, stretch, palette, provider) is
  one menu that shows its current value. An on or off is one switch. A
  number is a slider with its value beside it, on one line with its
  label.
- **Label on the left, control on the right,** in one column, so the eye
  runs down the labels.
- **Actions apart from settings.** Things that change the document's
  structure (Add, Duplicate, Remove, Ungroup, Run the tools) sit in one
  row at the foot of the section they act on, and are not mixed in with
  settings.
- **Help on demand.** A sentence of explanation belongs to a setting's
  tooltip or a folded “About” line, not under every control. What stays
  on screen is state a person needs: what a row applies to, and what the
  canvas leaves out.
- **Nothing a row cannot use.** A control that does not apply is left
  out, not shown disabled with a reason, except where a person would
  look for it and needs the reason.

Setup's routing table and part cards follow the same rules.

### The layered stretch

Seiza's layered stretch treats large and fine structure apart, so it
needs more than each pixel. The canvas draws it live, through Seiza's
compositor: when Studio opens a store it reads every band at a quarter of
the resolution from the store's pyramid, and a layered stretch measures
its maps from that copy (the HDR core compression's base and the contrast
recovery's large-scale layer), again only when a setting that moves them
changes. The curve, the core compression, the HDR tail and the detail gain
are worked out per pixel, on the GPU for the canvas and on the CPU for an
export, so moving Black point, Background or Core compression redraws at
once. The HDR layered stretch reaches as far as the picture's headroom;
in an SDR picture it rolls off to white. Each band is stretched on its
own, so calibrated red, green and blue keep their balance through their
shared statistics. Two things a layered stretch reads need the whole
image at full resolution, so Studio works them out as tasks while a
person edits, with their progress in the status line: the fine blur that
star-core compression measures detail against, and, for red, green and
blue calibrated together, their luminance, which the stretch reads and
each channel then follows. Until a plane is done the canvas draws without
it; when it is, the canvas draws from a source that adds it to the
store's channels, its tiles load again, and exports read it too. On the
Cat's Eye store a band's fine blur takes under half a second.

A band's stretch is resolved from samples of the band. When Studio opens a
store it reads patches spread across the image, which are fast but can
miss a small bright object, and then samples every band evenly over the
whole region every input covers as a task (0.2 s on the Cat's Eye store).
When that is done the stretches are resolved again from it and the canvas
redraws.

### What is built

In `crates/psf-studio-core/src/studio/recipe.rs` and
`crates/psf-studio-core/src/studio/palette.rs`, with tests in
`crates/psf-studio-core/src/studio/recipe_tests.rs`:

- parts of seven kinds (Nebula, Color, Luminance, Stars, RGB stars,
  Emission lines, Empty) and seven recipes made of them;
- palettes per part, slots recorded on layers, masks per part;
- `routes`, `add_layer_showing`, `add_part`, `use_recipe`.

In the spike app (`parts.rs`, `widgets.rs`), all in the workspace:

- the tree shows, on each input's row, the parts the input goes to, or
  “not used”;
- over the layers, the Recipe and Add part menus;
- an input's controls show “Goes to” (one chip per layer that shows it; a
  click selects the layer) and “Add to” (any part, or Top);
- a part's controls hold Blend, Palette, the slots' inputs, Add layer,
  Ungroup and Delete;
- the layout rules below: fields with the label on the left, menus in
  place of rows of buttons, segmented controls for two or three choices,
  folding sections, and help text hidden until “?” is on. The processing
  tools use the same fields and menus.

### Building a panel or a page (2026-12-11)

Build a new panel or page from these, rather than from bare `div`s, so it
looks like the rest:

| For | Use | In |
|---|---|---|
| A row's inspector | `Panel`: `.group()` or `.named(…)` begins a group | `widgets.rs` |
| Settings, the start page, a run, Picture setup | `Page`: `.card(…)` begins a card, `.end(…)` adds a button beside the title. A block of a page returns a `Panel::of_cards()` | `page.rs` |
| A label and its control | `field` in the inspector, `SettingRow` on a page | both |
| On or off | `on_off`, which is one button; `SettingRow::switch` on a page | both |
| Choices | `choice_row` for two or three, `choice_flow` for more, `menu` for many | `widgets.rs` |
| Buttons that do something | `actions` in the inspector, `action_line` on a page, with `main_action` for the one a person came for and `unavailable` for one that cannot be used yet | both |
| A list of files or folders | `ListRow`, with `trash` at its end | both |
| A table | `Table`, whose number columns line up at their right | `page.rs` |
| A question before a change | `question` | `widgets.rs` |
| A warning, a progress bar, a section that folds | `warning`, `progress_bar`, `fold` | `widgets.rs` |
| What can be done with a layer as a whole | `layer_bar` | `row_bar.rs` |

Tried on the Sh2-157 Ha, OIII and SII stacks (recipe “Narrowband with its
own stars”, then Ha added to the Nebula part) and on the RGB stacks.

Also tried on a store of Ha, OIII, SII, R, G and B with star removal on
all six: the recipe “Narrowband with RGB stars” gives a starless SHO
nebula with the stars of R, G and B screened over it.

A recipe or part that shows stars apart (RGB stars, Stars) needs them
separated, so choosing one sees to it: every input the picture shows gets
the first star removal tool this computer has, a color group's inputs
together so the stars keep their colors, and `psf-guard` prepares the
store again, with its progress in the status line. Before, the recipe only
made the layers; the nebula kept its stars and the stars layers read
channels the store did not have. A document whose stars layers show no
stars says so under the Recipe menu. Without a star removal tool the
status line says what is missing.

**Gaia calibration of R, G and B** runs in the store preparation. Since
2026-11-28 the code is in the crate both programs build,
`psf_studio_core::calibration` (behind the crate's `calibration` feature,
which adds the `seiza` crate that seiza-compose already builds), so PSF
Studio can calibrate without the `psf-guard` program:
`calibration::calibrate_colors` is the hook `prepare_store` takes, on the
shared step `calibration::measure_color_gains`, and
`calibrate_colors` in `src/commands/studio_sources.rs` calls it.

- `studio-sources` fetches the plate solve of the first stack's reference
  frame, asking the server to solve it when it has none, and keeps it in
  the sources folder as `reference-solve.json`.
- The preparation measures the gains on red, green and blue as stacked
  and registered, where they still have their stars, through the solve
  carried to the stacks' grid and the installed Gaia colors.
- The gains are applied to every state of a channel: as stacked, after
  its tools, its stars, and with its background corrected. Then the sky
  of red and blue is levelled to green's in every state that has a sky,
  because a gain scales the sky too.
- `<store>.prepared.json` records what happened. The spike reads it, and
  resolves the stretches of calibrated red, green and blue from their
  samples together, so one stretch serves the three and the balance is
  kept. A document whose Color calibration step is off is left alone.

On the Sh2-157 stacks: the reference frame solved with 278 stars at
0.31 arcsec RMS, and 523 Gaia stars gave red x1.027 and blue x1.303.

A picture from stack files has no server to solve its first stack, so
`calibration::solve_stack_file` solves the file with Seiza
(`seiza::image_solve::solve_image`): around a pointing a person gives,
else with what the file's header says, else blind. On M 27's red stack it
found 492 stars at 0.57 arcsec RMS in under a second, and the preparation
then calibrated red, green and blue from 44 Gaia stars (red x1.628, blue
x0.927).

The catalogs are files on this computer, found in Seiza's standard places
(`seiza::data_paths`): the catalog's environment variable, beside the
program, then the folder `seiza setup` and PSF Guard's Settings install
into (`~/Library/Application Support/fyi.Seiza.seiza/catalogs` on a Mac,
or `SEIZA_CATALOG_DIR`). Calibration reads `stars-gaia-photometry.bin`;
solving a stack file reads a star catalog such as
`stars-deep-gaia17.bin`, and `blind-gaia16.idx` when the file records no
pointing. A PSF Guard that installed its catalogs with default settings on
the same computer is therefore found with nothing to set up. When a
catalog is missing, the reason names the file and the folders that were
searched, and the note that shows the reason has an **Open Settings**
button.

**Catalogs and models (Settings).** Studio's **Settings** page, opened
from the top bar or the start page, lists Gaia photometry, the star
catalog, the blind index, the Seiza noise model, the Seiza sharpen model
and ONNX Runtime. Each
row shows what Studio uses the item for, whether it is on this computer,
its path and its size. A missing item has one button per source, with the
source Studio prefers first:

1. *A connected PSF Guard server on this computer* (`localhost`,
   `127.0.0.1` or `::1`). Studio asks the server which folders it reads
   (`GET /api/astrometry/catalogs/files`) and reads the files there. No
   file is copied, and there is no button to click. Studio checks that a
   listed file is on this disk at the listed size, so an address of this
   computer that forwards to another one is treated as a remote server.
   Studio keeps the two folders in `catalogs.json` in its settings folder,
   so the files are found while the server is not running. `calibrate.rs`
   and the plate solve read a catalog from Seiza's standard places when it
   is there and from the remembered folder otherwise
   (`settings::catalog_source`, `calibration::GaiaSource::At`); the
   models' folders are resolved the same way
   (`settings::noise_config_from`), each model on its own: Studio's own
   models folder first, then the server's (`Config::more_models`).
2. *A connected PSF Guard server on another computer.* **Download from
   *server*** downloads the server's copy
   (`GET /api/astrometry/catalogs/files/{key}`) into Seiza's standard
   catalog folder, or for a Seiza model into the noise model folder,
   through a partial file that is renamed once it is whole. A download
   whose connection broke off asks for the rest with a `Range` header, up
   to four times, and a later install goes on from the partial file. The
   partial file's name includes the size and the time the server listed,
   so a partial file of an older copy is never continued. **Stop** removes
   the partial file. The download is checked against the listed size; the
   server sends no hash.
3. *Seiza's public downloads.* **Install** runs the code PSF Guard's own
   installer runs, from `psf-studio-core`'s `downloads` feature:
   `catalog_install::install` for a catalog (verified against Seiza's
   manifest), `noise_model::install::download_model` for a model, and
   `noise_model::install::download_runtime` for ONNX Runtime (verified
   against its SHA-256). Studio has no async runtime, so
   `run_download::until_stopped` starts one for the download and drops the
   download when a person clicks **Stop**.

ONNX Runtime is built for one kind of computer, so Studio never downloads
a server's copy: it reads the copy of a server on this computer, or
installs the public release. After a model or ONNX Runtime is installed,
Studio reads its list of tools again. A process opens ONNX Runtime once;
when Studio already opened another copy, the Tools controls explain that
Studio must be restarted to use the new one.

The server lists and sends only the files in its fixed list: the three
catalogs it resolves, and the regular files under its noise model
folder's `models` folder, each model's under its own kind (`noise_model`
or `sharpen_model`, by the task its card gives). A request names a key from the list, never a path. Both
routes sit behind the API's sign-in; a Studio token may read them, as it
may read any other `GET`.

`PSF_STUDIO_SERVERS_ARE_REMOTE=1` makes Studio treat every server as a
remote one and read no server's folder in place, to test a download from
a server on this computer.

The control socket has `settings` (the rows and their states), `install`
(one row by key, with an optional source) and `stop_install`, and
`psf-studio-mcp` has the same three as `studio_settings`, `studio_install`
and `studio_stop_install`.

**The star stretch** is the step “Star stretch” in the Stretch stage, with
an amount from 0 to 8. The RGB stars part adds it. The preparation runs
Seiza's `stretch_rgb_stars`, the call PSF Guard's RGB stars use, on the
calibrated channels with and without their stars, and writes the result
as the three stars planes: one linked display layer. The record lists
those planes as stretched for display, and the spike draws them as they
are. A change of the amount is applied by preparing the store again
(“Run tools”). Since 2026-11-28 the choice is made where the stars are: a
stars input's **Stretch** is **Star stretch** (with its Amount), **As the
input** or **Own Stretch step**, a Stretch step of those stars, and the RGB stars
group's is **Star stretch** or **Each input's**. Before, the stars' inputs
only said "By the Star stretch step", and giving the stars another stretch
meant finding that step under Stars and lines and turning it off. The
store keeps the stars one way for the Star stretch and another without it,
so a change to or from it needs the tools to run.

**The tools run on their own** (`studio/app/src/processing/auto_run.rs`, 2026-11-28).
When the inputs to prepare, their tools or the tool steps on layers differ
from what the store holds, Studio starts the run 1.2 s after the last
change, and not while a slider is held, a run is under way or a store is
opening. A run is started once for the same tools: one a person stopped,
or one that failed, waits for **Run tools** or the next change. **Runs:
Automatically / When I click**, under an input's tools, turns this off.

**Star reduction without the Star stretch** read the reduced stars over
the wrong scale on the canvas until 2026-11-28. The canvas blends the
plane of reduced stars into its band before the band's stretch, reading
both over the band's scale; the plane was kept over its own largest
sample, so it read brighter than the stars it replaced, and stars grew as
the slider rose while exports shrank them. The plane is now kept over the
band's scale. Stars the store holds stretched for display are found as
they are; stars kept as stacked are found on the band stretched as
Seiza's star stretch does by default. On M 27 at one star, 0%, 50% and
100% read 1.000, 0.872 and 0.744 on the canvas and in the CPU render. PSF Guard's star reduction and its saving of the amount in
the `narrowband` settings are not carried over yet.

**Tools not run yet.** Studio compares each input's tools, deconvolution,
color group tools and continuum subtraction with the ones the store was
prepared with. When they differ, the toolbar shows “Tools changed for Ha,
OIII, SII” and a **Run tools** button, and each affected input's row says
“tools not run”. A color group's tools count for each of its inputs, and
continuum subtraction for each line. The tools a store was prepared with
are kept beside it, in `<store>.tools.json`, with the store's size and
modification time, so the flag is still there after Studio restarts. A
record of another version of the store, such as one prepared outside
Studio, is not read; the document's tools are then taken as prepared.

A star removal in Studio always keeps the stars it removes, linear, with
Unscreen Stars off: `psf-guard` sets those settings itself
(`rc_astro::keep_linear_stars`), and Studio does not show them. A store's
new stars become inputs; they get a layer of their own only when the
picture has no stars layer yet, so the stars are not added twice.

**The Layered, HDR stretch** is Studio's default in place of the automatic
midtones stretch (plain Layered until 2026-11-29): a new document's
stretches are changed by `Document::use_starting_stretch`, and PSF Guard's
own default setup is not.
The layered stretch blurs the image, so it cannot be a table resolved from
samples. The preparation runs each such channel's whole stretch chain with
Seiza's stretch stack (`color_steps::stretch_for_display`) on the
channel's last linear state and adds the result as `<channel>@stretched`.
Calibrated red, green and blue with the same stretches are stretched
together as one color image. The spike draws a stretched plane as it is
wherever the view applies the channel's stretches. Changing a layered
stretch's settings takes effect when the store is prepared again. The
stars of such an input follow it: the input with its stars put back is
stretched with the very stretch the starless input got (the same input
range and Seiza's resolved plans, `color_steps::DisplayStretch`), and the
stars are taken out of that with the unscreen Seiza's star screen uses, so
screening them over the starless input gives the input with its stars.
Stars already stretched by the star stretch are left as they are.

**Stopping a run.** While Studio prepares a store or a picture, the top bar
shows **Stop**. The run is started in a process group of its own, so Stop
ends `psf-guard` and the tools it started, and the partial store it was
writing is removed; the store and the picture stay as they were, and the
tool results already finished are kept for the next run. Stop works on
macOS and Linux; a run started from Studio does not end when Studio
quits.

**From stack files, with no server.** `psf-guard studio-files --channel
ha=Ha.xisf --channel oiii=… --output picture.pgtiles` prepares the same
store from FITS or XISF stacks a person has. It builds the same list of
channel stacks `studio-sources` downloads and runs the same preparation,
so tools, calibration, the star stretch and the layered stretch are the
same code on both paths. The files are read where they are; the sources
folder holds their paths (`paths.json`), the plate solve and the tools'
results. The first file is plate solved on this computer for color
calibration. A stack often records no pointing, so `--pointing
RA,DEC,SCALE` gives the solve its start; a blind index would remove the
need. On the Sh2-157 R, G and B stacks this path gave red x1.028 and blue
x1.304, against x1.027 and x1.303 through the server.

**One command to the editor.** `psf-guard studio` prepares a picture
from either source and opens it in Studio:

```bash
psf-guard studio --server http://localhost:3000 --db my-db --project 11 --target 17 --folder ~/Pictures/studio --name sh2-157
```

```bash
psf-guard studio --channel red=R.xisf --channel green=G.xisf --channel blue=B.xisf --pointing 348.94,60.17,1.03 --folder ~/Pictures/studio --name sh2-157-rgb
```

The picture's store and document are `<name>.pgtiles` and `<name>.json`
in the folder. A document that is already there is kept, and the store is
prepared for it. The application is given with `--app` or the
`PSF_STUDIO_APP` environment variable; `--no-open` prepares without
opening.

**Opening from inside Studio and from PSF Guard.** Studio lives in
`studio/`, a workspace of its own, and its program is `psf-studio`.

- **What Studio opens when it starts** (built 2026-11-28,
  `studio/app/src/panels/start.rs`). A store given with `--open` comes first.
  Otherwise Studio opens the picture it had open when it last ran, with
  the row that was selected: it keeps that picture's store and document
  paths in `last-picture.json` in its settings folder, written whenever
  the open picture or the selected row changes. When that picture's store
  or document is gone, or there never was one, Studio shows its start
  page. A `psf-studio://` link that starts Studio opens its own target in
  place of the last picture. The generated example is drawn only with
  `--example` and by the benchmark.
- **The start page** shows in place of the tree, the canvas and the
  inspector while no picture is open, and over the picture when a person
  clicks **Open** in the top bar; **Back to the picture**, or a second
  click on **Open**, shows the picture again. It has three blocks:
  - **Recent pictures**: the pictures in Studio's pictures folder that
    have both a store and a document, newest first by when the document
    was last written, twelve at the most. Each row has the picture's name,
    when it was last changed, and whether its inputs came from stack files
    or from a PSF Guard server. A click opens the picture.
  - **New picture from stack files**: **Add stack files…** asks for the
    files, one stacked FITS or XISF file per filter, and lists them with
    the choices [The start page builds a picture's inputs](#the-start-page-builds-a-pictures-inputs-2026-12-08)
    describes.
  - **Open from a PSF Guard server**: **Choose a server and target…**
    opens the server panel, as the **PSF Guard** button does.

  The control server's `start` method and `studio_start` read the page,
  show or hide it, and open a listed picture; `state` has `start_shown`.
- **Add stack files…** on the start page asks for stack files, and **Open
  picture** opens the ones on the list. Each file's channel comes from its
  `FILTER` header with PSF Guard's filter classifier, or from the file's
  name, unless a person chose another in the list. Studio prepares
  the files itself with `psf_studio_core::prepare`, the code `psf-guard`
  runs: registration, the document's tools and deconvolutions on this
  computer, background extraction, continuum subtraction and the layered
  stretches. The colors stay uncalibrated, with a note that says why.
- **Shared code.** `crates/psf-studio-scene` holds what turns a document
  and its store into the Seiza picture that is drawn; see “Where the code
  lives”. `crates/psf-studio-core` holds what both programs run:
  the document model and tile store, image steps, frame reading
  (`image_io`), the color steps (registration, background extraction,
  display stretches, continuum fits, the filter classifier), registered
  channels with their Linear steps, preparing a store, and the
  processing tools (`tools`). Processing tools run behind the
  `LinearTools` trait, which `tools::host::HostTools` implements on PSF
  Guard's workers and on this computer's tools. PSF Guard keeps plate
  solving and Gaia color calibration, which it passes to `prepare_store`
  as a hook; Studio's hook is `calibrate.rs`.
- PSF Guard's color stacks show **Open *target* in PSF Studio**, a link of
  the form `psf-studio://open?server=…&db=…&project=…&target=…`. The
  application registers that scheme (`studio/bundle-macos.sh` writes the
  `Info.plist`). Studio takes only links whose server is HTTP or HTTPS,
  and opens the target itself (see "Connecting Studio to a PSF Guard
  server").
- Both show the run's last line in the top bar while it prepares, then
  the picture. Pictures are kept in Studio's own folder, by target or by
  the set of files, so opening one again keeps its document.

The link carries no token, so a server with user accounts refuses Studio's
requests; Studio has no sign-in yet. Nothing runs on the server for the
button: the page only makes the link.

**Cropping.** The document records what the picture keeps
(`Document.crop`): **Auto**, the largest rectangle every input covers,
which the preparation measures with Seiza's `crop_report` (the crop PSF
Guard's previews call "Inscribed") and records in `<store>.prepared.json`;
**Trimmed**, the smallest rectangle that holds every pixel all inputs
cover, which the preparation measures with Seiza's `covered_region` (the
crop "Bounds", PSF Guard's "Trim to covered box") and records as
`trimmed_crop`; **Whole**, the full grid with the empty edges registration
leaves; or the frame committed with the **Crop** tool, which stays inside
the automatic one. Set it on the Final picture, or with the tool.

A store prepared before `trimmed_crop` was recorded has it measured when
a picture first needs it (`prepare::measure_trimmed_crop`): the stacks are
read at full size, 512 rows at a time, and the record is rewritten with
what was found. The app does this off the window's thread when a person
chooses **Trimmed**, and the CPU render does it for a document that keeps
the crop. Until then, and when no pixel is covered, **Trimmed** keeps
every pixel. `CropRecord::Trimmed` is upright, as `Whole` is: turning the
picture gives it the automatic crop, turned. A document with this crop
does not open in a version from before it.

A committed frame is `CropRecord::Region`: `x`, `y`, `width`, `height`
and an `angle` in degrees. The picture is turned clockwise by the angle
under the frame, about the frame's centre, so the cropped picture is
`width` by `height` at any angle and the part of the document it shows is
the rectangle turned the other way. `x` and `y` are the rectangle's corner
before the turn and can be negative: a tall picture turned a quarter turn
has a wide frame whose corner before the turn is left of the document.
An angle of 0 is not written, so a document saved before the crop could be
rotated reads as it did and is written back unchanged, and no cache key
changes for an upright crop.

**The Crop tool** follows Photoshop and Affinity Photo. `crop_tool.rs`
holds the tool's state and its settings in the tool options bar;
`crates/psf-studio-core/src/studio/crop.rs` holds the frame's geometry
(`CropFrame`), which has no window in it and is tested on its own.

- **The crop is written on commit.** While the tool is in hand a
  `CropSession` holds the frame and the crop the document had. The canvas
  shows the whole picture, dimmed outside the frame, and a fit fits the
  whole picture. **Commit crop** or Return writes the frame to the
  document, as one edit; **Cancel crop** or Escape leaves the document as
  it was. Both put the tool down, so the canvas shows the cropped picture.
- **Taking another tool in hand commits.** Photoshop asks; Affinity Photo
  commits. Studio commits, and the status line says the crop was committed
  because another tool was taken in hand and that Undo restores the crop
  the picture had. A change is then neither lost nor applied without a
  trace, and no dialog interrupts the change of tool.
- **A session follows the document.** `follow_crop_tool` runs before the
  canvas is drawn again. It starts a session when the tool is taken in
  hand, commits it when the tool is put down, and starts it again from the
  document when Undo, Redo or the Final picture's Auto or Whole changed the
  crop underneath.
- **Ratio.** Free, Original (the shape of the part every input covers),
  nine listed ratios and a custom one. A corner follows the pointer along
  whichever of width and height it pulls further; a side resizes the frame
  about the middle of the opposite side. Choosing a ratio keeps the frame's
  area where the picture has room, so Swap and Swap again give the frame
  back.
- **The frame stays inside the picture.** The limit is the automatic crop,
  or the whole document when the store has not measured it. A frame is
  inside when its four corners are, as the document has them. A drag is
  worked out as a straight path from the frame closed onto the side that
  stays to the frame the pointer asks for; each side of the limit bounds
  how far along that path the frame may go, so a turned frame stops
  exactly where a corner reaches the picture's edge. An upright frame of
  any shape follows the pointer along each axis on its own.
- **Angle.** A drag outside the frame turns the picture by the angle the
  pointer goes round the frame's centre. The Angle setting shows the part
  of the angle within 45° of a quarter turn; 90° left and 90° right add
  quarter turns. A turn keeps the frame's centre and shape and makes it
  smaller where the turned picture has no room, worked out from the frame
  as it was before the turn so that it grows back.
- **Guides** are settings of the tool, not of the document: none, thirds,
  a grid, diagonals, the golden ratio, a golden spiral in eight
  orientations, or a centre cross. `guide_lines` gives them as line
  segments in shares of the frame's width and height.

**How a rotated crop is drawn.** Seiza's compositor draws a picture
upright: `GpuView` has a centre and a zoom and no angle. Studio does not
change that. The rotation is a view transform in Studio's own present
pass, and one resampling by Seiza for an export:

- **The canvas.** `Frame::turn` is the angle. For a turned picture the
  renderer has the compositor draw each pane upright into a square cell as
  wide as the pane's diagonal, which holds the pane at any angle
  (`studio/render/src/turn.rs`). The present pass reads each surface pixel
  from its pane's cell through the turn, with the GPU's bilinear filter,
  and draws nothing outside the frame, which is upright on the surface. An
  upright picture is drawn as before, pixel for pixel, with the compositor
  cutting it off at the crop. The cells take about twice the memory of the
  upright targets and exist only while a turned picture is shown. The
  view's centre stays the document point at the middle of a pane, so
  panning, zooming and every pointer position go through one function,
  `CanvasState::document_at`.
- **The crop frame, its handles and its guides** are drawn by the present
  pass too (`Frame::marks`), from the frame's rectangle on the surface and
  up to 64 line segments. They are on the surface only: a sampling of the
  picture, a preview and an export do not have them. The control socket's
  capture is of the surface, so it shows them.
- **An export.** The picture is rendered by Seiza on the CPU, upright,
  over the frame's bounds in the document plus three pixels
  (`CropFrame::rendered_region`, `TURN_MARGIN`). `CropFrame::turned_out`
  then turns the frame out of it with Seiza's
  `seiza_stacking::resample_affine`, with Lanczos-3 and on the CPU. The
  three pixels are what the kernel reads on each side of a sample; where
  the frame's edge is the document's, Seiza reads the edge's pixels again.
  - **The export is sharper than the canvas.** The canvas is a preview: its
    bilinear filter averages the four nearest pixels, and Lanczos-3 reads
    the 6 × 6 nearest. Through one turn of 7.5°, stripes one pixel wide
    keep 71% of their contrast in an export and 57% read bilinearly, and a
    one-pixel star keeps 87% of its height above the sky against 65%
    (`a_turned_export_is_sharper_than_bilinear_and_does_not_ring_beside_a_star`).
  - **It does not ring.** Seiza limits each sample to the lowest and the
    highest of the 36 pixels it was interpolated from, so a bright star
    gets no dark ring and no sample is outside the range of the picture
    around it. This limit takes no noise estimate and compares nothing
    with zero, which is why it suits a stretched picture where
    registration's Lanczos-3 clamp, built for a calibrated frame, does not.
  - **Quarter turns are exact.** A frame turned by quarter turns reads
    every sample from one pixel, which Seiza copies: the record keeps its
    width and height both even or both odd so that the turned rectangle
    starts on a whole pixel. An upright crop is not resampled at all.
  - **A picture is turned by 90° through the same record.** The top
    bar's **Turn 90° left** and **Turn 90° right** (`turn_picture`, the
    control socket's `crop` with `turn`) commit the quarter turns the Crop tool's own
    buttons make, without the tool: `turned_record` starts a crop from the
    document's, turns it, and records it. Nothing new is stored, so the
    canvas, exports, masks and heals follow as they do for any turned
    crop. A picture with nothing cut from it is turned from the whole
    limit each time, so the row or column a quarter turn gives up to
    start on a whole pixel comes back with the next turn, and a picture
    turned back upright has the automatic crop again. The Final picture's **Auto** sets the whole
    limit at the picture's quarter turn (`automatic_crop_as_turned`), and
    is shown selected for that record, so a turned picture is not shown
    as **Drawn** and **Auto** does not turn it back. History describes a
    change of quarter turns as a turn (`CropRecord::quarter_turns`).
- **What is stored in document pixels stays there.** Painted masks,
  heals, protected regions and file layers are in the uncropped, upright
  picture's pixels. They are composited upright with the picture and
  turned with it at the end, so none of them moves. A stroke painted on a
  turned canvas is placed through `document_at`. A file layer is the one
  case that cannot follow: a file of the rotated crop's size, as an export
  is, has no corner in the upright frame to be placed at, so Studio refuses
  it and says that only a file of the picture's whole size lines up. **Open
  in external editor** writes the whole frame upright, as before.
- **What is measured from the picture.** The stretches Seiza resolves from
  the picture, the histogram, the parity report and the server preview are
  measured over an upright rectangle of the document
  (`Studio::crop_rect`). For a rotated crop that is the largest upright
  rectangle inside the turned frame, about the same centre, which holds
  only pixels the picture keeps. The server preview of a rotated crop is
  therefore that part, not rotated.

Seiza needs no change for this. A rotation in the compositor itself
(`GpuView` with an angle, and a CPU `render` of a turned region) would let
the canvas draw a turned picture without the cells and let an export
choose its interpolation, such as Lanczos; that is a choice for Seiza's
owner, not a need.

**Mask editing.** The brush paints or erases on any mask: a layer's, a
step's, or a shared mask's touch-ups. A layer's mask can be painted with
the layer selected or with its row under Masks selected, where the canvas
shows the mask itself. **Undo stroke** removes a mask's
newest stroke (`Document::remove_last_stroke`). A painted mask has a
**Blur**, in document pixels, that softens the edge of every stroke
without changing them (`PaintedMask::blur`, drawn by `Stroke::blurred` on
the canvas and in the engine alike). The Blur slider is there as soon as
the mask brush is selected: on a row with no painted mask yet, Studio keeps
the value and the row's first stroke makes the mask with it.

**Brush size and feather.** The mask brush and the Heal tool share one
brush (`studio/app/src/canvas_tools/brush.rs`). **Size** is its radius in points on
screen, from 2 to 200, so the same brush covers more of the picture when
the view is zoomed out; a stroke stores the radius in document pixels at
the zoom it was drawn at. **Feather** is the share of the radius over
which a stroke's edge fades, from 0% (a hard edge) to 100%; a stroke
stores it as its hardness, 1 less the feather. `[` and `]` make the brush
smaller and larger, and Shift with `[` or `]` raises and lowers the
feather by 10 points. While either tool is selected, the canvas draws the
brush at the pointer: a circle at its radius and, with a feather, a
fainter circle where the fade starts. With the Heal tool and a source
set, the same circle is drawn where the next stroke will copy from, with
a cross at its centre. The circles are part of the stroke overlay:
`refresh_canvas` keeps the overlay without them, and a pointer move
replaces the canvas's strokes with that overlay and the circles, without
building a scene. The control server's `brush` method and `studio_brush`
set the tool, the size, the feather and the pointer's place, and `heal`
and `studio_heal` take a `hardness`.

**Continuum subtraction** runs when a store is prepared, when the document
has the step "Subtract continuum" (Continuum › Subtract on an Ha, OIII or
SII input). The fit is `color_steps::fit_continuum_line`, which PSF Guard's
color previews call too; Seiza's `subtract_continuum` then removes the
continuum. The fit measures stars, so it runs on the stacks as they came;
the subtraction is applied to each input in its last linear state (with its
background corrected, else after its tools, else as stacked), after the
background step. The line and its references must agree on their stars:
all starless or all with their stars, or the subtraction is skipped with
that reason, since otherwise the line would keep or lose the stars of its
references. OIII's continuum comes from G and B, the others' from R. The
result is a new input, `<line>@line` ("Ha line"), stretched as its channel
is, and the Emission lines part uses it when it is there, at half opacity.
A color recipe adds the RGB stars part when R, G and B lost their stars to
a star removal.

The fit needs to know where each stack clipped. `studio-sources` downloads
the clipping map the stacker wrote (`…/stack-previews/{job}/{group}/clipped`,
added for this). A map cannot be made from a finished stack, because only
the stacker sees which frames clipped, so stack files from elsewhere need an
explicit saturation level per input in the step's settings.

Seiza checks the profiles of held-out stars after the fit and refuses a fit
whose stars would keep cores or halos. On the Sh2-157 stacks it refused all
three lines, with and without PSF matching, although the photometric checks
passed. The worst stars were bright ones, and their residual came mostly
from sub-pixel registration offsets and non-Gaussian profile differences
between the narrowband and broadband stacks. Those show only on stars. So
when the line and its references are starless, Studio fits with Seiza's
`ContinuumTarget::Starless` (theatrus/seiza#524): the check still runs and
is reported, and the photometric checks decide. Starless, the three lines
are subtracted with the check on (weights Ha 0.264, OIII 0.187 and 0.306,
SII 0.337); with their stars kept they are still refused. PSF Guard's
previews still fit for images with stars.

Input deconvolution runs when a store is prepared, before the input's
tools, with the step PSF Guard's color previews run
(`color_steps::deconvolve`), and its result is kept in the sources folder.
The store holds the input after its deconvolution and its tools together,
so the view shows that state from either step on. A mosaic is not color
calibrated, because PSF Guard calibrates a mosaic with a solve of its
canvas, which Studio does not make yet.

Not built: choosing a server target from a list inside Studio, sign-in, tools per input in one table, continuum subtraction, groups in groups, and a recipe's small picture of its
parts. No luminance stack was at hand, so the Luminance part is covered
by tests only.

### What it needs

1. A record of the setup in the document: the recipe's name, the routing
   table, and each part's options. It takes the place of today's record of
   one palette and its slots.
2. Whether a part follows Setup or is edited by hand.
3. The Setup page.
4. Stars for more than one input at once, and an RGB palette over stars
   inputs.
5. Continuum subtraction as a shared step that Studio's preparation runs,
   giving a `<line>@continuum` channel. This is the largest piece: PSF
   Guard runs it after the channels are resampled and normalized together.

6. The controls laid out by the rules above, and the layered stretch.

Order: the layout first, since every later piece adds controls. Then 1 to
3, for the recipes that need nothing new (narrowband, RGB, LRGB, HaLRGB,
narrowband into RGB). Then 4, for RGB stars, and the layered stretch. Then
5.

## Pictures from light frames (2026-12-08)

Studio opened finished stacks only: a server's, or files made in another
program. A person with light frames and no PSF Guard catalog had to stack
them elsewhere first. Studio now stacks a target's lights itself when the
picture is set up, with the calibration matching, master builds and channel
integration PSF Guard uses.
[Stack light frames into a picture](../../studio/README.md#stack-light-frames-into-a-picture)
is the guide.

### Decision: one shared crate, and an index nobody sees

Three ways were weighed on 2026-12-08:

- Call Seiza's stacker from Studio directly. Small, but Studio would then
  match calibration frames, group flats and judge masters by its own rules,
  and a stack made in Studio would differ from PSF Guard's stack of the same
  frames.
- Run a PSF Guard server inside Studio. It would bring the catalog, grading
  and the job line, none of which a Studio picture needs, and PSF Studio
  ships without a PSF Guard program; see
  [Studio runs the flow; PSF Guard shares the steps](#studio-runs-the-flow-psf-guard-shares-the-steps-2026-11-25).
- Move PSF Guard's calibration and stacking code into a crate both programs
  build, and give each stacking picture a small index of its frames in PSF
  Guard's calibration schema. This was chosen.

`crates/psf-stacking` contains the moved code unchanged: the calibration
catalog, matching and master provenance (`calibration`), channel
integration with its checkpoints, reference choice and final pass
(`stacking`), frame headers, and the Target Scheduler access those modules
read. PSF Guard re-exports the modules at their old paths. The server keeps
what belongs to a catalog: the job line, grading, previews, color builds
and remote workers.

`psf_stacking::workspace` is the part written for Studio. It has no
catalog, no grades and no job line. `Workspace::run` takes a `Request` (the
chosen folders, the target and the calibration mode) and reports progress
as sentences.

The server's channel build (`mono_build::run_group`) and the workspace's
(`ChannelBuild::run`) take the same steps before
`integrate::integrate_channel`, and those steps are written once, in
`psf_stacking::stacking::channel` and `reference`:

| Step | Function | The rule it keeps in one place |
|---|---|---|
| Choose the reference frame | `reference::choose_oriented` | When the frames' orientations differ by more than registration accepts, the reference comes from the largest group it can align. The server passes each frame's plate solve; a workspace passes its rotator angle. |
| Resolve the masters | `channel::calibrate` | A plan that cannot be built stacks the group without calibration and explains why, unless calibration was required. A stopped build is not a failed plan. The checkpoint key is the selection and the masters applied. |
| Find the checkpoint | `channel::resume_checkpoint` | Which checkpoint a group has, what it must agree with to be extended, and that one the build cannot extend is removed before the build starts. A mosaic extends none. |

Each caller keeps what differs: where the frames and the catalog come
from, who hears the progress (a job's card, or a run's sentences), which
way the stack is published, and, on the server, the comet's track and the
worker on another machine that may integrate the channel.

### What a stacking workspace keeps

A picture stacked from lights has a folder beside its tile store, named
`NAME.stacking`:

| Path | Contents |
|---|---|
| `workspace.json` | The request: the folders, the target, the filters left out, the calibration mode. Setup's **Add folders…** and the trash can beside a folder rewrite it. |
| `index.sqlite` | The calibration frames of the folders, in PSF Guard's calibration schema, and the lights' ids. |
| `masters/` | The masters built from the calibration frames. |
| `stacks/` | One FITS stack for each filter, named `Target_Filter.fits`. |
| `work/` | Checkpoints, reference scores and a record of how each stack was built. |
| `outcome.json` | What the last run did, the request it ran with, when it ended, and the frame files the folders had (`InputsSeen`: a count and a digest of paths, sizes and times). Setup shows it as a table with a row for each filter, and `studio_stacking` returns it whole. |
| `failure.json` | Why and when a run did not finish. The next run that finishes removes it. |

The index is rebuilt from the folders on every run: new calibration frames
are imported and frames that are gone are forgotten. Nothing in it is a
person's decision, so deleting the folder loses only time. The picture's
name is made from the target and a digest of the folders, so choosing the
same folders and target again opens the same picture.

The frames are read where they are. Studio writes nothing into the chosen
folders.

### How a run decides what to build

Each run reads every header again, then for each filter:

1. Sorts the lights by capture time. The reference frame of the last build
   stays the reference while its file is unchanged. Otherwise Seiza's score
   chooses one, among the frames at the rotator angle most frames share
   when the headers record angles more than Seiza's rotation limit apart.
   PSF Guard applies the same rule from plate solves, which a workspace
   does not have.
2. Leaves the stack as it is when its lights, the method and the folders'
   calibration frames are the ones it was built from.
3. Resolves the calibration plan, building any master it lacks. In the
   automatic mode, lights with no usable set are stacked without
   calibration.
4. Leaves the stack as it is when the plan's masters are the ones it was
   built with. A calibration frame added for another filter ends here.
5. Resumes the stack's checkpoint when the frames already stacked are the
   first frames of the new list and the plan's masters are unchanged, so
   later frames are added without stacking the earlier frames again. Any
   other change stacks every frame again, and the stack's notes give the
   reason. A later night with its own flats adds a calibration session,
   which changes the plan, so its filter is stacked again; PSF Guard's
   checkpoints behave the same way.

A filter that no longer has lights loses its stack. A filter that fails
leaves the other filters' stacks in place; Setup shows the error.

Studio then prepares the stacks as it prepares stack files, with the same
channel naming, so every later step of the picture is the same for both.

### Checked on real frames (2026-12-08)

- Askar 107PHQ, North American: 44 lights in two filters, no usable
  calibration set in the folder. Every frame stacked, uncalibrated.
- Ultracat, Caldwell 33: 35 Ha lights against a rig folder of 3,108
  calibration frames. Master bias, dark and flat were built, and every
  frame stacked.
- Sh2 140 from nine nights, in the app: 45 Ha and 19 OIII lights with 20
  masters made by PSF Guard. Every frame stacked, each night with its own
  masters. Adding the ninth night and clicking **Update stacks** built OIII
  again and left Ha as it was.
- C925, Medusa Nebula: 45 OIII lights over nine nights at three rotator
  angles, with masters for each night. One frame stacked. Seiza found no
  registration for the others, including frames of the reference's own
  night; without darks it registered the frames on their hot pixels. The
  reference rule for rotator angles came from this set. Registration of
  faint, long-focal-length frames is Seiza's to improve.

### The start page builds a picture's inputs (2026-12-08)

Both **New picture** blocks first opened a file picker and started work
when it closed. A person could not see what Studio had read from the
files, correct it, or change a choice without picking the files again.
Each block is now a list that a person adds to and edits, with a button
that starts the work.

**Stack files.** **Add stack files…** adds files to a list. Each row shows
what Studio read from the file and has the choices the file does not
settle:

| Choice | Where it comes from | What changing it does |
|---|---|---|
| **Channel** | The `FILTER` header, or the file's name. | Opens the file as another channel. Required when neither gives one; before, such a file could only be renamed. |
| **Split into** | A three-plane file's filter. | Splits a one-shot-color stack another way (`OscMode`). |
| **Holds** | `stars` in the file's name. | Opens the file as the stars of its channel's stack. |

`new_picture::problems` lists why the list cannot make a picture: a file
without a channel, two stacks of one channel, stars with no stack of their
channel, an unreadable file. **Open picture** is disabled while it lists
any. A chosen channel is passed to `prepare_files` in `FileChoices::roles`
and is part of the picture's name, as a chosen split is. The picture's
sources folder records each file's channel, and
`psf_studio_core::prepare::picture_roles` reads it back, so adding an
input later or choosing another split prepares the file as the same
channel.

**Light frames.** **Add folders…** and **Add frame files…** add to a list
of inputs, and each change reads the headers again. The block then shows:

- under each input, the light frames and calibration frames found in it
  (`Scan::frames_in`), so a folder that gave nothing is easy to spot;
- the targets, when there is more than one, as buttons;
- a table of the chosen target's filters with, for bias, darks and flats,
  how many of the filter's lights have matching frames
  (`Scan::match_calibration`). The scan's calibration frames are put in an
  SQLite index in memory and each light is matched with
  `LibrarySnapshot::select`, the selection a run starts from. No master is
  built, so a count can be higher than what a run applies when a master
  cannot be built from the matched frames;
- **Stacked** or **Left out** for each filter (`Request::leave_out`). A
  filter left out has no stack, and a stack an earlier run built for it is
  removed. The filters left out are part of the picture's name: a picture
  without a filter has other inputs than the picture with it;
- **Calibration**: `CalibrationMode` as **Automatic**, **Every master** and
  **Off**, with a sentence on what the chosen mode does.

The control socket has the same choices: `stack_files` and
`open_stack_files` for the list of stack files, and `target`, `leave_out`
and `calibration` on `scan_frames` with `stack_chosen_frames`.

### Setup keeps the record, and the folders can change (2026-12-08)

Three things a person asked for after trying the flow:

- **The record is remembered.** `outcome.json` and `failure.json` stay in
  the stacking folder, so Setup shows how the stacks were built, and a
  run that failed, whenever the picture is open.
- **Setup tells when the folders changed.** While Setup is open, a thread
  lists the folders' frame files and compares their count and digest with
  the last run's (`workspace::inputs_seen`). It reads no header, so it is
  quick on a file server. Setup shows the result in a sentence
  (`stacking::folders_line`) and highlights **Update stacks** when a run
  would change the stacks. The look is repeated after each run, after the
  folders are edited, and on **Check the folders again**. **Stack
  everything again** runs with `RunOptions::fresh`, which removes the
  `work/` folder first.
- **The folders can be edited.** Setup adds and removes inputs in
  `workspace.json`. The picture keeps its name, which was made from its
  first folders. Stacking those first folders again from the start page
  therefore opens this picture and puts them back as its folders.

**The workspace file.** An exported `.psfstudio` file brings the JSON
records at the top of the stacking folder as `stacking/<name>.json`
entries of kind `stacking-record`
(`psf_studio_core::workspace::stacking_folder`). It brings nothing from
the folders inside: no index, master, checkpoint or second copy of a
stack, and never a light frame. An import puts the records beside the new
picture's store. Setup there shows the record and reports the folders as
not on this computer until they are changed. A run refuses to start while
any folder of its request is absent, so a disk that is not connected
cannot take frames out of the stacks. The first update after an import
stacks every frame. A build that predates the entry kind reads it as a kind it
does not know and ignores the entries.

### One way to add an input (2026-12-08)

The Inputs section had grown a button for each kind of file: **Add input
from a file…**, **Add stars from a file…** and **Add comet stack from a
file…**. A person had to know what a file was before adding it, and could
not change it afterwards. There is now one button, and what a file holds
is a property of the file that is set where the picture's files are
listed.

- `open::Holds` is what a stack file holds for its channel: a stack, the
  stars of one, or a stack made on a comet. It maps to
  `prepare::FileMarks`. A file named for its stars, and a stack whose
  headers record its comet, show what they hold (`Holds::shown_by`), and a
  choice does not change that.
- The start page's list and Setup's **Stack files** list draw the same
  rows (`Studio::stack_file_row`) and are checked by the same function
  (`new_picture::problems`): one stack, one stars file and one comet stack
  for each channel, and stars and a comet stack need their channel's
  stack.
- Setup's list (`new_picture::PictureFiles`) starts from the picture's
  sources folder (`saved_picture_files`). Edits are pending until
  **Prepare the picture again** (`Studio::apply_picture_files`), which
  gives the document an input for each new channel
  (`Studio::take_file_channels`) and prepares the picture from the whole
  list under its own name, so the picture and its edits stay. The list is
  read again when the run writes the sources folder.
- A file the picture already has keeps its channel and its split, and
  cannot be removed: the document's inputs and layers refer to them.
  A file that holds stars or a comet stack in the picture keeps that for
  the same reason. A plain stack can be marked later, which is the case a
  person asked for.
- A picture stacked from light frames takes added files too. A run that
  updates its stacks prepares the picture from the new stacks and the
  files a person added, with their marks and channels
  (`stacking::stack_and_prepare_once`).

The control socket's `add_input_file` keeps its `stars` and `comet`
switches; `picture_files` reads and edits Setup's list, and
`studio_picture_files` is its MCP tool.

### A page for the run (2026-12-08)

**Stack and open** used to leave the start page up while the run worked,
with only the top bar's line to show for it. A run of several hundred
frames takes minutes, so the run now has a page of its own.

- `psf_stacking::workspace::Workspace::run` reports `Progress` values, not
  sentences: `Reading` before the filters are stacked, `Filters` once with
  the filters the run stacks and their lights, `Filter` for the work on one
  filter's stack, and `Ended` with a `FilterResult` (built, up to date, or
  failed with the reason). `Progress::sentence` is the top bar's line, so
  the line reads as it did.
- Studio keeps what the run reported in `stacking::RunSteps`, which the
  run's thread writes and the window reads. `Studio::stacking_run_page`
  draws it in place of the start page: the three steps, a row for each
  filter, **Stop**, and the time since the run started.
- The page shows only for a run started on the start page
  (`StackingRun::from_start`). It stays while the picture opens, and stays
  with the reason when the run does not finish, with **Back to the
  choices** and **Stack again**. A run a person stopped shows the choices
  again. **Update stacks** in Setup draws the same table inside Setup
  while its run works.
- The control socket's `state` has `stacking_run` with the same rows.

The list of MCP edits (`mcp_feed`) was drawn only over the canvas, and
listed only document edits and a few actions. A person watching an
assistant stack a picture saw nothing of what it asked for. The list now
shows the requests that stack light frames, update stacks, change the
folders and change a picture's stack files (`mcp_feed::action_words`, by
method and parameters, so a request that only reads is not listed). It is
drawn over Setup, the start page and the run's page too, at the bottom
right corner because those pages have their own buttons at the top right.
A picture that is prepared again keeps its list; the list is emptied when
another picture opens.

### A server picture's stacks in Setup (2026-12-08)

A picture opened from the list of recent pictures is shown as it is; only
opening its target from the server panel asks the server for newer
stacks. Setup therefore has a block for a picture with a server link and a
`sources.json` the server sent (`server_stacks.rs`). It reads the kept
records, asks the server for the project's color stacks on a thread, and
`target_open::server_stacks` compares the two: the stacks that opening the
target again would give the picture, from the maker it was opened from. A
kept stack is paired with the listed stack of the same job and group, or
else with the stack in the same place among its channel's stacks, and is
**Up to date**, **Built again** or **No longer listed**; a listed stack
with no pair is **New**. A stack built again with another reference frame
or size sets the reframed warning.

**Update stacks** and the **Opened from** maker buttons run
`open_target` on the open picture's own store and document, with the
maker given, so the download, the share with other pictures and the
preparation are the ones the server panel uses. The server is asked when
Setup opens, after each run, and on **Check the server again**; the
control socket's `server_stacks` asks while Setup is closed.

### Mosaics (2026-12-08)

A request can list `panels`: the `OBJECT` headers of the targets that are
the panels of one mosaic. `target` is then the picture's name, or absent
for `mosaic_name`, which is what the panels' names share without a last
word that counts panels. The scan still lists each panel as a target;
`Scan::target_of` joins the chosen panels into one summary, each filter
with the lights of every panel.

A filter's build gives each frame its panel's number as `target_id`,
which is how the shared pipeline tells a mosaic's panels apart, and sets
`PreparedGroup::mosaic` and `Orientation::MosaicCanvas`. The rest is the
server's path: `mosaic::panel_references` chooses each panel's best frame
by the reference scores, `mosaic::plan` plans one canvas from them, and
the stack keeps no checkpoint. A filter that a panel has no lights of
fails with the panel's name. A stack whose lights are the ones its record
lists is still left as it is, before any frame is scored.

The start page offers **Picture of**: **One target** or **Mosaic**, when
the scan found more than one target. A mosaic starts with the targets that
have `panel` in their names. Heart and Soul Nebula, four panels with 1,339
lights of six filters from the Askar 107PHQ, made an 11,371 by 7,766 pixel
canvas.

### Not built

- Removing a file from an open picture, or changing the channel of a file
  the picture already has.
- Changing a picture's target, filters or calibration after it is
  stacked. Setup shows the filters left out and the calibration, and
  changes only the folders.
- A history of runs. Setup keeps the last run that finished and the last
  one that did not.
- A way to choose a file's channel when adding an input to an open
  picture. That file still needs a `FILTER` header or a name with its
  filter.
- Grading or excluding single frames. A frame is left out by moving its
  file out of the folders or into a folder named for rejects.
- Comet stacks and north-up stacks. PSF Guard builds these from catalog
  data a workspace does not have.
- Extending a mosaic's stack with new frames. A mosaic is stacked again
  from every frame, as on the server.
- A choice of stacking method, or of GPU use. A run uses the defaults.
- A live preview of the stack while it builds, and stacking on remote
  workers.
- Orientation groups from a WCS in the headers. Only rotator angles are
  read.
- Several targets in one picture, other than as the panels of a mosaic.
- A background fitted to each panel of a mosaic before the panels are
  joined. The background is extracted from the whole mosaic; see
  [What stays different from common practice](#what-stays-different-from-common-practice).

## Protected background regions (2026-11-27)

A Background extraction step keeps regions out of the sky it measures, so a
nebula's faint halo is not taken for sky and subtracted. With the step
selected, the canvas outlines its regions and its inspector lists them,
each with **Remove**. **Protect**, among the tools while the step is
selected, draws an ellipse: press at its centre and drag out to set its
width and height. Regions are stored as Seiza takes them,
`config.protected_regions`, in fractions of the image; the fit keeps them
and adds the catalog's when catalog protection is on. The background is
worked out when the store is prepared, so each input's background settings,
but for the strength the canvas applies, join the tools the toolbar compares
with the prepared record. A record written before then takes them as they
are when Studio opens the store.

## Driving Studio from an assistant (2026-11-26)

### Finding clipped pixels

Two toggles in the toolbar show where the picture is clipped. Both count a
pixel as the histogram does: clipped to white when one of its channels is
within 1/1024 of the pane's peak, and clipped to black when every channel
is within 1/1024 of 0.

- **Clipping** draws each pane's picture gray and dim, with pixels clipped
  to white in red and pixels clipped to black in blue, so the two colors
  are the only ones on the canvas. A red mark is one screen pixel wider
  than what is clipped, so a single clipped pixel shows as three by three.
  The area around the picture is not marked. The marks are of the screen's
  pixels: zoomed out, several of the picture's pixels share one, and a
  small clipped core can average below the peak. Zoom in, or use the
  loupe, to check one.
- **Loupe** follows the pointer over a pane with a panel of the picture's
  own pixels: an 11 by 11 square around the pixel under the pointer, each
  drawn 12 points wide in its color, with a red edge when it is clipped to
  white and a blue edge when it is clipped to black. Beside it are the
  pixel's place in the document, its red, green and blue in the working
  space (a clipped channel in red or blue), whether it is clipped, and how
  many pixels of the square are. A click places the loupe as well. The
  render thread reads the square from the scene of the pane the pointer is
  over, at full resolution (`Renderer::sample_picture`, as the histogram's
  samples are read), so the values are the picture's at any zoom and
  follow a slider as it moves. It draws 257 pixels across and keeps the
  middle 11, so a step that reads other pixels, such as a heal or
  Clarity, has 128 pixels around the loupe to read; a heal that copies
  from further away reads as not healed, and a step with a Scale above
  128 reads what there is. They are what the canvas draws; an export
  draws on the CPU and can differ from the GPU in the third decimal place.
  A pixel whose color the picture's Color space lacks has a green edge and
  one only the screen lacks a yellow edge, by the Gamut view's rule
  (`psf-studio-scene`'s `pixel_color.rs`), and the pointed pixel's warning
  says how far past the gamut's edge it is.
  **Loupe numbers** adds the pixel's brightness, hue and saturation, its
  CIE 1931 x, y and Y and CIE 1976 L*, a* and b* for D65 white, the
  square's mean and spread, and a line for each stack with its sample and
  its signal to noise, which the render thread reads from the store's
  full-resolution file.
- **Signal to noise** draws a map of one stack's signal to noise over the
  picture in false color. The ratio is the sample less the sky, over the
  noise of one pixel: Seiza's `frame_noise` of the middle of 64 squares,
  and Seiza's `sky_level` of the quarter-resolution plane. Both are of the
  stack before any tool, or after background extraction when that comes
  first; noise reduction lowers the noise that can be measured and adds no
  light. A thread of its own measures them when a store opens. The map is a
  Pixel math step of Seiza's compositor that reads the stack's plane
  (`psf-studio-scene`'s `signal_map.rs`), so it follows the zoom, crop and
  turn. The canvas adds it to the picture it packs for the GPU and to
  nothing else: the document, the histogram, the loupe's own colors and
  exports do not have it. The loupe reads a second packing without it.

An assistant working on Studio needs to see what Studio shows, not what a
screenshot of a covered window or an SDR capture leaves of it. Each window
listens on a control socket, `$TMPDIR/psf-studio/<pid>.sock`, made by
`studio/app/src/control.rs`, which only its user can open
(`--no-control` turns it off). A request is a line of JSON; Studio answers
it on the UI thread, within a few frames, as it does a click.
`psf-studio-mcp` (`studio/mcp`) is a Model Context Protocol server over
standard input and output that forwards its tools to these sockets.

- **State.** The rows a person can select, with their ids and settings;
  the selection; each pane's label, the place wanted, the place drawn and
  what the pane leaves out;
  the status line; the inputs whose tools changed since the store was
  prepared; the histogram's clipping; the loupe's last reading; and what
  Studio is still busy with.
- **View.** Move the view to a document pixel and a zoom, turn the
  Clipping view or the map of signal to noise on or off, and read the
  pixels around a document pixel with the loupe.
- **Edits.** Select a row, divide the canvas, merge settings into a step
  or a layer, run the tools. In a merge a `null` removes its key, and a
  stretch switched to another kind starts from that kind's settings. Edits go through the document as a person's
  do, and are saved the same way.
- **Waiting.** Busy lists what keeps the canvas from showing the document
  as it is: scenes being built or not yet drawn in their panes, a frame
  to draw, tiles loading, tasks and tool runs, and samplings not read.
  The server waits until it has been empty twice.
- **Seeing.** A capture copies the next frame the render thread draws, as
  the display was given it: 8-bit, or half floats on an extended surface,
  which the request may divide by a value (such as the HDR peak) before
  it is encoded. A covered window's surface has no texture, so a frame to
  capture is then drawn into one of the surface's size. A sample renders
  a region of the final picture on the CPU at full resolution, as an
  export does, and returns each channel's values with the shares above
  SDR white and at the peak, and an image of the region. It renders the
  region with 256 pixels of the picture around it: Seiza's render takes
  the area it is given as the whole picture, so a heal copying from
  outside a small region would otherwise copy the region mirrored.

The server opens a window on a copy of a document unless asked not to,
and closes only windows it opened: a window a person works in is theirs.

## Status and gaps (2026-11-27)

What works end to end, on the Cat's Eye (NGC 6543, C925 HOO and RGB) and
the Iris (NGC 7023, UltraCat 131 LRGB, `studio/experiments/iris-hdr/run.py`):

- HDR as a mode of the picture, through every stretch, Tone and export
  (AVIF HDR, float TIFF, FITS, XISF), with a Format choice on Export.
- BlurXTerminator, NoiseXTerminator and StarXTerminator per input or per
  color group, the removed stars kept as inputs and screened back up to the
  HDR peak, and a flag in the toolbar when tools changed since the store
  was prepared.
- Background extraction with regions drawn on the canvas, and a sky floor
  on the layered stretches for what it leaves.
- Seiza's Gaia color calibration, when the Gaia photometry set is
  installed.
- Image work off the UI thread, and `psf-studio-mcp` to drive and see a
  window.

Gaps to fix, roughly in the order they got in the way:

- [x] **BlurXTerminator's tile grid.** A soft pattern of seams between
  BlurXTerminator's tiles appears in its output and becomes the strongest
  structure in a dark narrowband sky once noise reduction and background
  extraction remove the rest. An overlap of 0.5 did not remove it. A
  sharpening step now has **Second pass, shifted** (`shifted_pass`): the
  tool runs again on the input moved 192 pixels down and right, its edges
  mirrored, and the two results are averaged, so the seams fall in
  different places. On the Cat's Eye's OIII the difference of the two
  passes showed the seams clearly (7 to 9 times the power around them, at
  an RMS of 2 × 10⁻⁴), 446 pixels apart across and 348 down, so the
  average keeps 22% and 16% of their fundamental: about 80% of the pattern
  goes. It doubles the tool's time, and the second pass is cached on its
  own. Since 2026-11-27 the spacing is measured from the difference of the
  two passes (the autocorrelation of its profile across and down, the
  shortest strong lag), and when half of it is more than 24 pixels from the
  move, a third pass moved by half the spacing on each axis is averaged
  with the first in place of the second. A synthetic image with seams 446
  and 348 pixels apart is measured exactly.
- [x] **Sky floor on every stretch kind.** An input's stretch of any other
  kind has a **Sky floor** too, kept beside its model as `sky_floor` and
  drawn as PixInsight's histogram transformation after it, with shadows at
  the floor and midtones at the middle: `(x − floor) / (1 − floor)`, the
  layered stretches' floor in an SDR picture. After an HDR stretch it
  shapes the range below white and keeps the headroom. On the Iris's
  luminance under the automatic midtones stretch, a floor of 0.15 took
  the sky's median from 0.16 to 0.01. PSF Guard's settings leave it out.
- [x] **A knee for every stretch in HDR mode.** The picture's Knee moves
  where every stretch continues into the headroom, and the tail reaches the
  peak at the band's brightest sample, so no core is left flat at the peak.
  Core compression for any stretch was built later on 2026-11-27 (Seiza
  #527 at 545a1257): Seiza's `ResolvedCore` takes the HDR layered
  stretch's compression on its own (the formula is shared, so Layered,
  HDR is unchanged), and `TransferStage::Core` applies it before whatever
  stretch follows, reading a map of the blurred log measured from the
  band's quarter-resolution copy. On the GPU it rides the layered
  machinery with a core-only flag, and the stretch is the row after it. A
  Stretch step that is not layered has **Core compression** (Amount,
  Threshold in sigmas, Size in pixels), kept beside its model as
  `core_compression`; with HDR the tail reaches the peak at the brightest
  value after the compression. The compression reads the input as stacked,
  so only an input's first Stretch step has it and applies it; the layered
  stretches, which read maps of the input too, are offered only there as
  well. Found on the way: Seiza's GPU stretch-row
  cache returned a key's place in its list as the row, which went wrong
  once a layered stretch had a row after itself; each key keeps its row
  now. The knee is the picture's, not each stretch's, except that a GHS
  stretch has a **Headroom from** and a **Headroom amount** of its
  own since 2026-11-29 (see the HDR paragraph of
  [Output stretches](#output-stretches-2026-11-26)).
- [x] **Stars' own stretch and star reduction.** A stars input can take a
  stretch of its own, and a stars layer or group a Star reduction (see
  “A stretch of their own, and star reduction”). Since 2026-11-27 the star
  stretch of RGB stars is drawn on the canvas: Studio stores keep the stars
  linear, and the canvas works out the stretched stars from the whole image
  in the background (Seiza's RGB star stretch: each star sample over the
  range of the three channels with their stars, then the midtones curve
  `1 / (1 + 3^amount)`), keyed by the amount, with the stars reduced in
  full as a second plane a layer blends toward. A store prepared before
  keeps its stretched stars.
- [x] **Frame limits.** A frame now draws up to 24 layers, 15 masks and 12
  layered stretches. Past those a layer is still left out or drawn with its
  curve alone, and the pane says so.
- [x] **Inputs whose stars a layer shows.** An input was listed as not used
  when only its stars were in the picture; it now shows where its stars go,
  such as “→ RGB stars (stars)”.
- [x] **Tools after the background.** Each tool is a step of its own, in
  any order with the background extraction, per input (see “Each tool is
  a step”).
- [x] **Undo history.** **Undo** and **Redo** in the toolbar and the Edit
  menu (⌘Z, ⇧⌘Z, and `studio_undo` and `studio_redo` through
  `psf-studio-mcp`) go back through up to 200 edits of the document. Edits
  less than 0.7 seconds apart, such as one slider drag, are one edit.
  Opening another picture starts the history again. A run of the tools is
  not undone: undoing its edits flags the inputs to run again.
- [x] **Tool runs.** **Run tools** during a run queues one more run, which
  starts with the document as it is once the store the first run prepared
  is open; the toolbar says “Changed since this run started” and offers
  **Run again after**. A stopped or failed run drops the queued one. PSF
  Guard's color tools (`color_rc_astro`) run as a color group's tool
  steps. Since 2026-11-27 the narrowband settings that act after the
  channels are mapped are drawn live: the balance (the Narrowband step's
  inspector turns it on and moves its shadow protection and boosts), which
  the scene worker resolves in the background from H-alpha, OIII and SII at
  a quarter of the resolution through their stretches, with Seiza's
  `balance_narrowband`, and which each balanced channel's stretch ends with
  (`TransferStage::Balance`); and the green reduction, an adjustment layer
  (`Adjustment::GreenReduction`) made from a setup's settings and written
  back to them. Star separation, star processing, the star stretch and
  star reduction are Studio's own steps already. Tried on a copy of the
  Cat's Eye: the balance took OIII's teal down to H-alpha, the green median
  of a 1024-pixel square from 0.211 to 0.154.
- [x] **Layers.** Done 2026-11-27: groups nest up to four deep (Seiza's
  `MAX_GROUP_DEPTH`; deeper ones are flattened by Seiza and refused by the
  document); a group's layers can pass through, each blending straight onto
  what is beneath with the group's opacity and masks; a group can be
  clipped and healed (the heal is its top member); a layer's own adjustment
  can be behind a shared mask; a layer behind a shared mask keeps a painted
  mask (`painted_too`), which limits it as well; and a layer clipped to one
  behind a shared mask is behind it too. An entry behind two shared masks
  is listed as not drawn. Range masks were built later on 2026-11-27
  (Seiza #527 at 3de8a5b3, `RangeMask`): **Mask by brightness** on a
  layer, an adjustment layer or a step on the layers or the picture sets
  From, To (the far end is “the brightest”, for HDR) and Softness. A layer
  that shows an input reads its own value; an adjustment, a step or a
  group's end reads the luminance of what it changes. CPU and GPU agree
  (`range_masks_match_the_cpu`). An input's own steps take none, since they
  are baked into the input. Layers and
  parts move with Move up and Move down, and a part dragged moves whole. A layer dragged within its part goes above the
  row it is dropped on, or below it when dropped on the row's lower half
  (tried in the window on the Iris's RGB stars), so it no longer needs the
  thin gap between two rows.
- [x] **One way to adjust.** Done 2026-11-27: steps on the picture are
  adjustment layers (“Steps on the picture are adjustment layers”), drawn
  by Seiza's compositor, which draws a heal and Tone's local contrast
  beneath other layers, in a group or not, in stages.
- [x] **History panel.** Done 2026-11-27: the tree ends with History, the
  document as opened and each edit in a few words (`describe_edit`
  compares the document before and after: a layer added, removed or moved,
  a setting with its value before and after, the first two changes named
  and the rest counted), with the edits undone dimmed. Clicking an edit
  undoes or redoes up to it; the later ones stay to redo. Tried on the Iris
  copy: going back two edits put both opacities back and left Redo on.
- [x] **Setup and hand-off.** Done 2026-11-27: the document records the
  recipe its layers were made with; the Combined picture's inspector
  starts with Tools by input, every input's tools in order with the inputs
  a run is due for; and Open in external editor writes the final picture
  as a 16-bit TIFF beside the document, opens it in its default app, and
  reads the file back when the app saves it, through the Finish stage's
  junction, until Use Studio's result. Choosing a server target and
  signing in from Studio were built later the same day (“What is built,
  and how it differs”). Setup was built the same evening as the user
  chose: **Setup** is a row of the tree's pane (the first row then; fixed
  at the foot of the pane since 2026-11-29, see “One tree”), and choosing
  it covers
  the canvas, not the tree, with the recipes that fit (the one the layers
  started from marked), each input's tools and where it goes (with **Add
  to**), and a card per top-level part with its blend, palette slots,
  and the inspector's bottom bar to move or remove it, then **Add part**. It
  stores nothing: every line is read from the layers and every control
  edits them, so Undo covers it. Any other row of the tree shows the canvas
  again (`studio/app/src/panels/setup.rs`).
- [x] **Heals.** Done 2026-11-27: a heal is matched to its surroundings,
  its shift measured when it is made from the ring around the stroke and
  the ring around its source, on the picture the heal reads (rendered on
  the CPU); Option-click sets the source, which the canvas marks, and a
  selected heal shows where it copies from; a heal with an adjustment
  layer selected is a Heal layer right above it, so above Star removal it
  fixes the starless picture; a stars layer's heals fix its stars inside
  its group. Seiza stages a heal or Tone's local contrast in the stack, in
  a group or not, with its clip and computed mask. Tried on the Iris copy:
  a heal above Star removal measured a shift of (0.019, 0.012, 0.005).
- [x] **Tools and stretches beneath other layers.** Done 2026-11-27: a
  tool layer in a group runs on its group's members beneath it and its
  result goes back in their place; an output stretch resolved from the
  picture's statistics beneath other layers reads samples of what is
  beneath it, rendered on the CPU in the background at the canvas's
  patches. What the scene worker resolves in the background (these
  samples and the narrowband balance) is published, so samplings, exports,
  heal measurements and tools' images draw it too.
- [x] **UI thread.** A store given at start with a readable document
  beside it opens on a thread of its own after the window shows: the
  window answers with the document's steps while the canvas draws one
  black pixel, then the store (the Iris answered in 0.8 s and drew its
  picture at 4.5 s). A store with no document still opens first, since the
  default flow needs its inputs' names. Export and the parity check build
  their scene on their own threads; a full-resolution TIFF of the Iris
  took 3.7 s.
- [x] **Tried in the app** on the Iris (`psf-studio-mcp`, with its new
  `studio_add_step`): two Tone and color steps with painted masks draw
  together; selecting each shows the histogram of its area (18.5% above
  SDR white in the brightened core, none in the darkened corner); and a
  midtones stretch after the HDR layered stretch keeps the headroom (the
  core's brightest 1.09 at one stop). A Finish step or a layer's own
  adjustment with a range mask or a shared mask was drawn over the whole
  picture; it is now left out, and the pane lists it, until the canvas
  draws such masks on steps.

## Masked stretch, star removal after a stretch, and measured starting values (2026-12-09, proposed)

This section records what was decided on 2026-12-09 and what each part
needs from Seiza and from Studio. The masked stretch is built: Seiza's
kind and the **Masked** kind of Stretch step, which on red, green and
blue calibrated together follows their luminance; see
[In Studio](#in-studio) and [On color](#on-color). One recipe, **LRGB
with a Masked stretch**, starts luminance, red, green and blue as Masked
under a Curves layer; see
[The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe).
The other parts are not built.

### Decided

- **Seiza gets a masked stretch, and Studio offers it** as a kind of
  Stretch step.
- **A star removal runs before or after its input's stretch.** The person
  chooses. Neither is the only correct order.
- **The Star stretch stays.** It is one way to stretch the stars
  differently from the rest of the picture. The choices in this section
  are added beside it and replace none of the ones a stars input has now.
- **A new step may start from values Studio measures on the picture,**
  where a rule of processing practice gives the value.
- **Studio does not blink or grade single frames.** PSF Guard does that.
  The entry “Grading or excluding single frames” under
  [Pictures from light frames](#pictures-from-light-frames-2026-12-08)
  stays not built for that reason.
- **Studio downloads a stack's rejection map from PSF Guard.** See
  [Rejection maps from PSF Guard](#rejection-maps-from-psf-guard).
- **A mosaic stays one canvas per filter.** See
  [What stays different](#what-stays-different-from-common-practice).

### Masked stretch

A masked stretch brightens an image in many small passes. Each pass
applies a midtones curve through a mask made from the image as the pass
found it, so a sample that is already bright moves less than a dark one:

```text
mtf(m, x) = (m − 1) x / ((2m − 1) x − m)
x ← x · x + (1 − x) · mtf(m, x)        one pass, on one channel
```

The faint parts rise about as far as an ordinary stretch takes them. The
bright parts never reach white, so a galaxy's core and the bright stars
keep their color and their structure. The result has less contrast than
an ordinary stretch, and a bright star is drawn as a small core in a wide
halo. It is rarely the only stretch of a picture; see
[Where a masked stretch is used](#where-a-masked-stretch-is-used).

#### In Seiza

- A new `seiza_stretch::StretchModel` kind, `masked`, with the
  settings `target_background` (the level the background is brought to,
  0.125 to start with), `iterations` (the number of passes, 100 to start
  with, at most 1,000), `clipping_fraction` (the share of samples the
  black point clips, 0.0005) and `background_low` and `background_high`
  (the background is the median of the samples between them once the
  black point is taken off, 0 and 0.05).
- Seiza resolves the stretch from samples of the whole image, as it
  resolves every other kind.
- Each pass sets its own strength. With a background `b`, a target `T`
  and `n` passes, pass `i` aims the background at
  `a = b + (T − b) / (n − i)` and uses the midtones value that takes `b`
  to `a`. The mask holds the background at `b · b + (1 − b) · a`, and
  the next pass starts from there.
- On one channel the mask is the channel, so the whole stretch is one
  curve of the sample's value. The resolved form is four numbers
  (`black`, `background`, `target`, `iterations`) and stays `Copy` in
  `ResolvedCurve`. On a large image Seiza reads the curve from a table.
- When the image has no sample between the background limits, or its
  background is already at the target, the curve only clips at the black
  point.

Because the stretch is a curve, Studio draws it live from the stretch
table like a generalized hyperbolic stretch. It can be an input's first
Stretch step, a later one, or an Output stretch. It does not need the
maps a layered stretch reads.

**A very dark background runs more passes.** A pass that lifts the
background too far at once falls where it should rise, and midtones come
out darker than the tones below them. A pass rises everywhere when its
midtones value is at least `(11 − 6√3) / 13`, about 0.0467. With 100
passes and a target of 0.125, the first pass is under that value once
the background is under about 0.000065 of white after the black point.
Seiza therefore runs the fewest passes with
which every pass rises, up to 1,000, so `iterations` is the least number
of passes and the resolved curve holds the number that runs. 1,000
passes rise everywhere down to a background of about 0.000006.

#### In Studio

**Masked** is a kind of Stretch step: an input's first stretch, a later
one, or an Output stretch. Its controls are **Background**
(`target_background`, 0.05 to 0.5) and **Iterations** (`iterations`, 10
to 1,000, written as a whole number). The clipping fraction and the
background limits are stored with the step and have no control: their
ranges are too fine for a slider.

- **A first Masked stretch works on the input's whole range.** Every
  other kind resolves on a range whose white is the input's 99.9th
  percentile, which suits a curve that takes the brightest stars to
  white. On that range the sky of a deep stack is often above the masked
  stretch's target, and every bright star is already at white, so the
  stretch would only clip. A first Masked stretch divides the range by
  the input's brightest sample (`TransferStage::Scale`), and Seiza
  resolves it from the samples on that range
  (`BandStretch::masked_white`, `masked_analysis`). No sample of the
  input is then above white. Red, green and blue calibrated together
  share one range, whose white is the brightest sample of the three.
- **Red, green and blue calibrated together follow their luminance.**
  The curve is resolved from the luminance of the three inputs and maps
  that luminance. Each channel is then scaled as the luminance was, so a
  bright star keeps its color; see [On color](#on-color). An input that
  is not calibrated with the other two, and a later Masked stretch, are
  mapped by the curve itself. The other plain kinds on calibrated red,
  green and blue still map each channel by one shared curve. In the sky
  each channel follows the plain mean of the three instead, as under a
  Layered stretch. Luminance weighs green most, so green's noise moves
  with it while red's and blue's do not, and a gray sky came out with
  about 2% less green than red and blue, more where a channel is noisier.
- **It takes no core compression.** The stretch holds bright cores back
  itself, so the core compression controls are hidden for it
  (`takes_core_compression`).
- **In an HDR picture** a first Masked stretch continues above the
  picture's knee as every plain curve does, with its white at the
  brightest sample. On the stacks of [On color](#on-color), with 2 stops
  of headroom, the brightest sample of the exported picture went from
  0.90 to 1.69, the median and the 99.9th percentile stayed where they
  were, and no sample under 0.7 moved by more than 0.001.
- **As a later Stretch step or an Output stretch** it resolves from what
  the steps before it drew, on the range they left, as every plain curve
  does.
- **The CPU and the GPU draw it alike.** The canvas reads it from the
  stretch table. The CPU compositor maps samples through Seiza's
  `PreparedCurve`, which reads the curve's table for a tile's worth of
  samples and keeps the newest tables, so a picture drawn tile by tile
  builds its table once.
- **One recipe starts inputs as Masked**: **LRGB with a Masked
  stretch**, which changes all four inputs and adds a Curves layer; see
  [The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe).
  The other recipes change no step. Color inputs alone under a Layered,
  HDR luminance were tried as Masked and kept less star color than
  Layered, HDR; see
  [Under a luminance layer](#under-a-luminance-layer).
- **On the web** a Studio picture's Stretch step offers Masked with the
  same controls, from `static/src/generated/stepControls.json`. The
  stretch stages of a processing setup do not offer it: PSF Guard's own
  color builds stretch a stack on the 99.9th percentile range, where a
  masked stretch only clips. They need the whole range first.

#### On color

Keeping a bright area's color is the main reason to use the stretch on
color. Two ways to draw it:

1. **Seiza's color strategies as they are.** **Luminance** runs the
   curve on the luminance and scales the pixel by one factor, which
   holds the color. **Each channel** masks a channel with itself.
   **Linked** uses one curve for the three.
2. **The pixel's own passes.** Each pass masks red, green and blue with
   the intensity of the pixel (half the sum of its least and greatest
   channel) or its value (its greatest channel) as the pass found it. It
   costs one step for each pass on each pixel on the GPU, or a table
   indexed by a channel's value and the pixel's mask.

**Measured on 2026-12-09** on the red, green and blue stacks of one
target (20 frames of 30 s each, 6248 × 4176), background extracted and
color calibrated in Studio, with a target of 0.125 and 100 passes. The
color is that of the halo of the field's brightest star, 10 to 22 pixels
from its center, where red, green and blue are 1 : 0.61 : 0.31 before
the stretch. Saturation is `(max − min) / max` of the three channels:

| Form | Halo's red, green, blue | Saturation |
|---|---|---|
| Before the stretch | 1 : 0.61 : 0.31 | 0.66 |
| One curve on each channel | 0.45, 0.39, 0.30 | 0.36 |
| The curve on the luminance, the pixel scaled by one factor | 0.58, 0.37, 0.19 | 0.66 |
| The pixel's own passes, masked by its intensity | 0.50, 0.39, 0.25 | 0.49 |
| The pixel's own passes, masked by its value | 0.45, 0.35, 0.22 | 0.52 |

The rows after the first were worked out from the picture exported
before its stretch.

One curve on each channel draws the star nearly white. A Layered, HDR
stretch of the same inputs, which follows their luminance, draws it
orange.

Decided from the measurement, and built: on red, green and blue
calibrated together, a Masked stretch follows their shared luminance, as
a layered stretch does. That keeps the color and is the form Studio's
layered stretches already use. The pixel's own passes keep less color,
cost a step for each pass on each pixel, and are not planned.

The stage is `seiza_compose::TransferStage::LuminanceCurve`
(`LuminanceCurveStage`), with a GPU twin. A plain curve maps the
luminance held in another input, and the channel's sample is scaled as
the luminance was, both measured from the curve's black. Two limits
follow the layered stretch's color channel:

- Within one noise sigma of black the stage divides by that sigma, so
  the sky's noise is not multiplied into color.
- A channel that would pass the stage's peak is held at the peak. In an
  HDR picture the peak is above white, which gives a channel brighter
  than its luminance room.

Without the luminance input, a sample is mapped by the curve itself.
`BandStretch::transfer_noting` builds the stage for a first Masked
stretch of linked inputs, from `LinkedLuminance::masked_analysis`.

**Measured in Studio on 2026-12-09**, on the same stacks and the same
halo, from pictures exported as 32-bit FITS:

| First stretch of red, green and blue | Halo's red, green, blue | Saturation | Pixels with a channel at white |
|---|---|---|---|
| Masked, following the luminance | 0.64, 0.40, 0.20 | 0.69 | 4 |
| Layered, HDR | 0.84, 0.60, 0.31 | 0.64 | 525 |

Over every bright pixel of the picture, Masked keeps more color where
the picture is brightest. Grouped by the mean of a pixel's three
channels in the Layered, HDR picture, the mean saturation is:

| Brightness | Masked | Layered, HDR |
|---|---|---|
| 0.4 to 0.6 | 0.46 | 0.45 |
| 0.6 to 0.8 | 0.46 | 0.42 |
| 0.8 to 0.95 | 0.31 | 0.23 |
| 0.95 and above | 0.13 | 0.06 |

The CPU and the GPU draw the stage alike: over the test picture of
`gpu_parity_tests`, the mean difference is 0.0003 and the greatest
0.0011, in an SDR and an HDR picture.

#### Under a luminance layer

Tried on 2026-12-09 on an LRGB picture of the Iris Nebula: luminance,
red, green and blue masters of 300 s frames, 9463 × 6258 after the
crop, opened in Studio as files. Three choices of first stretch were
exported as 32-bit FITS. Saturation is the mean over the pixels in each
range of brightness; the brightness is the mean of a pixel's three
channels in the first picture.

| | Layered, HDR on all four | Masked color, Layered, HDR luminance | Masked on all four |
|---|---|---|---|
| Saturation, brightness 0.4 to 0.6 | 0.39 | 0.34 | 0.40 |
| Saturation, 0.6 to 0.8 | 0.39 | 0.33 | 0.42 |
| Saturation, 0.8 to 0.95 | 0.24 | 0.23 | 0.28 |
| Saturation, 0.95 and above | 0.05 | 0.06 | 0.13 |
| Halo saturation of the 300 brightest stars, median | 0.150 | 0.137 | 0.159 |
| Of those stars, how many keep more color than in the first column | | 13 | 271 |
| Pixels with a channel at white | 0.22% | 0.40% | 0.02% |
| Sky | 0.15 | 0.15 | 0.126 |

Masked color under a Layered, HDR luminance kept less color than
Layered, HDR color. A luminance layer scales each color pixel to the
luminance's brightness. In a star or a bright core the Layered, HDR
luminance is brighter than the Masked color, which holds them back, so
the scaled color passes white in a channel, where Studio rolls a color
off toward white.

Masked on the luminance as well kept the most color and left a tenth of
the pixels at white. That picture is darker and has less contrast, as a
masked stretch gives, and needs a Curves step after it.

An earlier try on the stacks of [On color](#on-color), with a copy of
the green stack as the luminance, gave the same result: the halo of the
brightest star had a saturation of 0.53 under Masked color and 0.65
under Layered, HDR color. There the scale in the halo was 1.36 under
Masked color and 0.90 under Layered, HDR color.

So Masked color pays off under a luminance that also holds its stars
below white, and not under the luminance stretch a new picture starts
with. The **LRGB** and **LRGB with emission lines** recipes keep
starting color inputs as Layered, HDR. They change when a new picture's
luminance starts held at or below 0.8 (see
[Starting values measured from the picture](#starting-values-measured-from-the-picture)).
A person who wants Masked on all four inputs chooses the recipe below.

#### The LRGB with a Masked stretch recipe

Built on 2026-12-09. The recipe makes the parts of **LRGB**, then:

- changes the first Stretch step of luminance, red, green and blue to
  Masked with a Background of 0.20 (`MASKED_RECIPE_BACKGROUND`), every
  other setting at its starting value;
- adds a Curves layer on top of the picture at the amount a new Curves
  layer has, 0.5.

A new Curves layer darkens the tones below mid gray, and takes a sky of
0.20 to about 0.15, where the other kinds of stretch start the sky. A
Background of 0.125 under the same curve left the picture too dark, and
0.25 left the sky gray.

A first stretch that is already Masked keeps its settings, and a picture
with a Curves layer in no part gets no second one, so choosing the
recipe twice changes nothing the second time. Choosing another recipe
afterwards changes no step: the stretches stay Masked and the Curves
layer stays, as a star removal step stays when a recipe that needed it
is replaced. The recipe is the first that changes steps
(`RecipeSteps::MaskedWithCurves`; every other recipe is
`RecipeSteps::Kept`).

On the Iris picture above, opened again as a new picture, the recipe
against the **LRGB** recipe's start:

| | LRGB | LRGB with a Masked stretch |
|---|---|---|
| Sky | 0.15 | 0.15 |
| Saturation, brightness 0.25 to 0.4 | 0.32 | 0.42 |
| Saturation, 0.4 to 0.6 | 0.39 | 0.47 |
| Saturation, 0.6 to 0.8 | 0.39 | 0.46 |
| Saturation, 0.8 to 0.95 | 0.24 | 0.28 |
| Saturation, 0.95 and above | 0.05 | 0.10 |
| Halo saturation of the 300 brightest stars, median | 0.150 | 0.194 |
| Of those stars, how many keep more color than under LRGB | | 295 |
| Pixels with a channel at white | 0.22% | 0.03% |

The curve raises the saturation of the midtones as well as the
contrast, so the recipe's picture has more color in the nebula than the
uncurved Masked picture in
[Under a luminance layer](#under-a-luminance-layer).

**Choosing a recipe asks first.** A recipe replaces layers, and this one
changes steps too, so Studio no longer applies a recipe on the first
click. In Picture setup each recipe is a card that is clickable as a
whole, and the card of the recipe in use shows **In use**. A click on a
card, or a pick in the **Recipe** menu above the layers, shows what the
recipe replaces (`Recipe::step_changes` adds the steps it changes) with
**Use this recipe** and **Cancel**. The web's **Recipe** dialog works the
same way: a click selects a recipe and **Use this recipe** sends
`choose_recipe`. The MCP server's `studio_use_recipe` and the
`choose_recipe` edit command still apply at once: the caller has already
chosen.

#### Where a masked stretch is used

| Use | What the person does | What Studio does |
|---|---|---|
| The color of an LRGB picture | Stretches red, green and blue with a masked stretch at the starting background. The luminance sets the brightness, so the odd star profile and the low contrast of the color do not show. | A Masked stretch of red, green and blue calibrated together follows their luminance ([On color](#on-color)). The **LRGB with a Masked stretch** recipe starts the color and the luminance as Masked; see [The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe). The **LRGB** and **LRGB with emission lines** recipes do not start color inputs as Masked: under the luminance stretch a new picture starts with it kept less star color than Layered, HDR; see [Under a luminance layer](#under-a-luminance-layer). |
| A bright core | Stretches the picture as usual, then draws the core alone with a masked stretch. | A Stretch step takes a mask and a second curve; see [A second curve under a mask](#a-second-curve-under-a-mask). |
| A wide field of small stars | Stretches the whole frame with a masked stretch. Stars stay small and keep their color. | Offers Masked as the first stretch when the stars are small and crowded; see [Starting values measured from the picture](#starting-values-measured-from-the-picture). |

After a masked stretch the picture usually needs contrast. The **LRGB
with a Masked stretch** recipe adds a Curves layer for it. A person who
chooses Masked in a Stretch step gets no contrast step automatically:
they add a Curves or a generalized hyperbolic step, or raise the Sky
floor.

#### A second curve under a mask

A core needs two stretches of the same linear input, joined through a
soft mask: the ordinary stretch outside the core and a gentler stretch
inside it. Built on 2026-12-10 as a layer, not as a second curve in the
Stretch step (`second_stretch.rs` in `psf-studio-core`, `edge_match.rs`
in `psf-studio-scene`). The guide's section is "Give a bright core a
second stretch".

**A layer shows its input before the input's stretch.** A layer that
shows an input, or a group, has the setting **Input shown**
(`LayerRecord::before_stretch`). With **Before stretch**, and an
Output stretch of its own that is on, the layer is drawn with that
stretch alone:

- The plan marks the layer's channel (`ChannelPlan::before_stretch`)
  and leaves the input's Stretch steps out of it. The layer's own
  Output stretch then stretches the linear channel, as a group
  stretched after combining is stretched.
- The input's steps after its stretch are not drawn on the layer. They
  were set for the first stretch.
- With the layer's own stretch off, nothing would stretch the layer, so
  it shows the input after its Stretch steps as any layer does, and the
  setting is not offered.

A picture's layers already hold one plan for each layer, so two layers
of one input can be stretched differently with no second copy of the
input.

**The second stretch is the layer's own Output stretch, and the join is
the layer's mask.** The layer lies over the layer that shows the input
after its first stretch. The compositor mixes the two as
`(1 − w) · first + w · second`, where `w` is the layer's mask: any mask
a layer can have. The partial recipe **Second stretch for a bright
core** (`Document::add_core_stretch`) sets this up in the luminance
part:

- a layer right above the luminance layer, named for the input with
  "bright core", that shows the same input before its stretch;
- on it, an Output stretch that is a Masked stretch at a Background of
  0.125;
- a shared mask named "Bright core of" the input: the input as its
  first stretch draws it, at a Reach of 3, smoothed by 32 pixels. It is
  0.73 where the first stretch gives 0.9 and 0.13 where it gives 0.5.

A picture with no luminance part is not offered the recipe. The setting
works on a group too, so red, green and blue can be given a second
stretch by hand: a group of three layers with **Before stretch**
and an Output stretch of its own. No recipe makes that group yet.

When another partial recipe changes the luminance to another input, the
bright core layer and its mask change to that input with it.

**Match at the edge.** The two stretches must be equally bright where
the mask fades out, or the join shows as a ring. `match_at_edge` finds
the Background of the layer's Masked stretch at which they are:

1. It finds where the layer's mask is between 0.05 and 0.25. Smoothing
   the mask at full size would be most of the work, so it first renders
   the mask with no smoothing, shrinks it eight times, smooths that,
   and picks the 16 tiles of 256 pixels that look to have the most of
   the edge. It then renders the mask in those tiles as it is drawn,
   and keeps the pixels of the edge. It needs 64.
2. It renders those tiles of the picture up to the layer, with the
   layer at no opacity: the picture beneath. It takes the median
   brightness of the pixels it found.
3. It renders the same tiles with the layer over all of the picture, at
   one Background, and takes the median brightness of the same pixels.
   A higher Background gives a brighter layer, so the search narrows
   between a Background that was too dark and one that was too bright. It stops when the two medians are within 1/255 of each
   other, after eight Backgrounds, or at an end of the Background slider
   (0.05 to 0.50).

The stack is read and every stretch is resolved from the whole image, as
for an export, so the result does not depend on what the canvas shows.
That is done once for all the Backgrounds: a Background changes nothing
else that is resolved. A picture that is open in PSF Studio has most of
the stack read already, and the match starts from that
(`match_at_edge_of_open_picture`). The function changes nothing. PSF
Studio runs it only when a person or an assistant asks for it, on a
thread from a copy of the document, and sets the Background when it
ends; the line under the button shows the Background
and the brightness at the edge, or explains which way the layer still
differs when no Background in the slider's range matches. The control
socket has `set_before_stretch`, `match_edge` and `stop_match_edge`,
and `state` lists `second_stretches` and `edge_match`; the MCP server
has `studio_set_before_stretch` and `studio_match_edge`.

**A view of a layer's own step shows the layer without its mask.** The
samples a layer's own Output stretch is resolved from are read through
a view that ends at that step. That view used to apply the layer's
mask, so a masked layer's stretch was worked out from an image that was
black wherever the mask hid the layer. The scene now leaves the mask of
the layer out of any view that ends at one of the layer's own steps
(`without_the_mask_of_the_layer_edited`). This also changes what a
person sees when they select a layer's own step: all of the layer.

**Why a layer and not a second curve in the Stretch step.** The open
question was whether the second curve belongs in the Stretch step or in
a second stretch of the input that a layer shows through a mask. The
layer was chosen because:

- every kind of mask a layer can have joins the two stretches, with
  the mask's own controls and its own row in the tree;
- both stretches keep all of their settings, and each can be any kind;
- it needed no change to Seiza or to how a store is prepared;
- the first stretch, and everything that reads it, is unchanged.

What it costs: the input's steps after its stretch do not apply to the
second stretch, so a person adds the ones they want to the layer.

On one real field, an LRGB picture of 59 megapixels, Match at the edge
set a Background of 0.163, with the layer and the picture beneath both at
0.38. The middle of the core went from 0.82 to 0.77. From 300 pixels out,
the median brightness of each ring moved by less than 0.001, and no ring
shows. The match took 119 seconds when each Background was a full export,
and takes 3 seconds as it is now.

**The canvas had to become faster first.** A Layered stretch reads maps
at a quarter of the picture's resolution, about 30 MB each for a picture
of that size. Seiza's GPU compositor copied every map a scene reads
whenever the scene differed from the one drawn last. With two panes open
that was every map of both panes for every frame, and preparing a frame
took 33 to 51 ms. The maps now stay on the GPU while a scene reads them,
and preparing a frame takes under 2 ms.

**Limits.**

- The web page does not offer the recipe, because Match at the edge is
  in PSF Studio only. A picture that has the layer is drawn the same
  on the web.
- Match at the edge sets one number, so the two stretches agree at one
  brightness. Across a wide edge they can still differ a little on
  either side of it.
- No recipe gives red, green and blue a second stretch as a group.

### Star removal before or after the stretch

Today a star removal is a linear step on an input or on a color group.
Its stars are an input of their own, `<input>@stars`, blended back with
Screen. The stars follow their input's stretch, or take a copy of it
with **Stretch on their own**, or take the Star stretch. All three stay.

The Star removal step gains **Removes stars**: **Before the stretch**, which is
what it does now, or **After the stretch**.

**Built 2026-12-10**, in a simpler form than the proposal under
[After the stretch](#after-the-stretch). Studio could already run a tool
on display values in two places: as one layer's own step, and as a tool
layer over the layers beneath it, which gets a layer of the stars it
took out. **Removes stars** moves a Star removal step between the inputs and
those places (`crates/psf-studio-core/src/studio/star_removal_place.rs`,
`Document::set_star_removal_runs`):

- A step for several inputs becomes a tool layer above the layers that
  show those inputs: in their group when one group holds them all, and
  in no group otherwise. Its stars layer goes right above it. The tool
  then runs once, on the color picture those layers make.
- A step for an input that one layer shows becomes that layer's own
  step.
- The stars inputs the step made go with it: the layers that showed
  them, a group left empty, and the steps that applied to those stars
  alone, such as their Star stretch. The stars layer starts shown when
  a layer showed those stars before, and hidden when none did.
- Back **Before the stretch**, the step takes the inputs its layers
  show: one input, one group of stacks, or every input.

**The stars are unscreened**
(`psf_studio_scene::late_tools::keep_unscreened_stars`). Studio computes
them from the image it gave the tool and the starless image the tool
returned, under the picture's peak, so the formula is the inverse of
Seiza's Screen in an HDR picture too:
`stars = peak × (original − starless) / (peak − starless)`. No tool is
asked for a star image of its own. The name a result is kept under ends
with a mark for this, so a removal that ran after the stretch before
this change runs once more. Over a tool layer the stars screen back
exactly. A layer's own Star removal step screens its stars over the
whole stack beneath it, which is exact only where that layer covers
what is beneath; unscreened stars are still closer there than the
difference was.

Not built:

- No display step on an input. The layer places above cover it.
- The inputs' stretches keep their settings when the step moves. The
  help text asks for a gentle stretch before the removal and contrast
  above it. A stretch that starts with a brighter sky for this case is
  left for the measured starting values.
- The Star stretch does not apply to the stars layer. A person lowers
  the layer's opacity or adds a Curves step to it.
- The dark-ring note for **Before the stretch**.

#### After the stretch

The tool reads the input as its Stretch steps drew it. This is the
simpler path for a person: the stars and the starless picture start at
the same brightness, so they go back together without matching.

- **The stars are taken out by unscreening**, so that Screen puts them
  back exactly: `stars = 1 − (1 − original) / (1 − starless)`. A tool
  that returns only the starless image gets its stars from this formula.
  A tool that returns its own star image is asked for the unscreened one
  where it has the choice.
- **The stretch before the tool keeps the sky bright and clips
  nothing.** What is clipped to black before the stars are taken out
  cannot be brought back in the starless picture. The input's first
  Stretch step therefore starts with a higher background and a black
  point further below the sky than usual, and the input's Sky floor and
  any later Stretch step are applied after the Star removal step. The
  person adds contrast there.
- **The stars are already stretched.** They take no stretch from their
  input.
  The Star stretch still applies to them, as a midtones curve on display
  values, to make them smaller before they are screened back.
- By [the rule for where a step goes](#the-rule), a tool on display
  values is a display step. This is the first tool that is a display
  step on an input; until now those sit on a layer, a group or the
  picture.
- A star removal that runs after the stretch runs again when a stretch
  before it changes. The toolbar's comparison with the prepared record
  includes those stretches for such an input.

#### Before the stretch

Nothing changes in what runs. One check is added: stars stretched much
less than the starless picture show a dark ring around each bright
star, because the star's halo stays in the starless picture at the
picture's brightness. The stars input's inspector shows a note when the
stars' curve and the input's curve differ by more than a set amount at
the brightness of a bright star's halo.

#### What a stars input can do, after this

| Choice | The stars are stretched |
|---|---|
| **Follow the input's stretch** | As the input is, from the input's analysis |
| **Stretch on their own** | By their own copy of the input's Stretch steps |
| **Star stretch** | By Seiza's star stretch, a midtones curve at the amount set |
| Star removal **After the stretch** | Already, as the picture was when they were taken out; the Star stretch can still dim them |

### Starting values measured from the picture

Every step takes its starting values from
`crates/psf-studio-core/src/studio/step_defaults.rs`, and each value is
either Seiza's default or one fixed number; see
[One source of starting values for every step](#one-source-of-starting-values-for-every-step-2026-11-29).
A fixed number cannot follow the picture. A person who processes by
hand does not start from one: they look at how deep the stack is, how
bright the object is and how much of the frame it fills, and choose.

- The module gains `measured_settings(operation, evidence)`. `evidence`
  holds measurements Studio already makes or can make from the whole
  image: the sky's level and noise, the samples of each band, the
  quiet patches a Background extraction found, the detected stars and
  their sizes, and the catalog object's size on the frame.
- A measured value is written into the step when the step is made, like
  any starting value. The document then holds a number. Studio does not
  measure again later or change a step a person has seen.
- Without the evidence, such as before the whole-image sample is done,
  the step starts from the fixed value as now.
- A document from before keeps every value it has.
- Measurements come from the whole image. Patches spread across the
  image can miss a small bright object, which is why Studio resolves a
  stretch again from an even sample of the whole image.
- PSF Guard's web editor reads fixed starting values from
  `static/src/generated/stepDefaults.json`. A measured value has to
  come from the server for the picture at hand.

Each row is a rule of processing practice and the value it gives. No
threshold is chosen yet; see
[Try each value on real stacks](#try-each-value-on-real-stacks).

| Rule | Starting value | Measured from |
|---|---|---|
| Show what the noise supports and no more. Signal that is fainter than a chosen level is treated as background: leveled, darkened and smoothed more. | **Sky floor**, and the strength of the first noise reduction, start from that level. | The sky's noise after the stretch |
| The image's median is not the sky when nebulosity fills the frame. | The sky level a stretch anchors on is the level of the quiet patches. Seiza's stretches read the image's median today, so they need a sky level they can be given. | The quiet patches of the Background extraction |
| A faint object needs a lighter background to stretch against than a bright one. | The layered stretch's `target_background` starts between about 0.15 for a bright object and 0.25 for a faint one, in place of Seiza's 0.15 for every picture. | The brightness of the object against the sky |
| A stretch that separates large structure from detail should be sized to the object's features. | The layered stretch's `scale_separation` starts small for an object of small features and large for one that fills the frame. | The catalog object's size, or the size of the bright structure |
| A wide range is handled by one stretch and then a compression of the core alone, which is quicker than many careful curve steps. | A Multiscale HDR layer on lightness, through a core mask, with **Scale** sized to the bright structure. Large scales keep the core brighter than what surrounds it. | The share of the object above a set brightness after the stretch |
| In an LRGB picture, luminance brighter than about 0.8 takes little color, however saturated the color is. | The luminance's stretch and core compression start so that the object, apart from its stars, stays at or below 0.8. An overlay marks what is above it, as the clipping overlay marks what is at white. | The samples of the luminance after its stretch |
| The color of an LRGB picture needs every color present, and need not look right in brightness. Its sky is not black, and it is not sharpened hard. | Color inputs start with no sharpening and with the sky above black. They start as Masked once the luminance starts held below white; see [Under a luminance layer](#under-a-luminance-layer). | The recipe |
| Narrowband channels are aligned by subtracting each channel's own sky level before any stretch. Stretching a channel to line up its histogram changes the color. | Each line's sky is brought to one level before the lines are combined, and the lines are stretched each on its own. | Each line's sky level |
| A star removal after a stretch needs the sky kept. | See [After the stretch](#after-the-stretch). | The step's **Removes stars** setting |
| Each contrast step brings up noise. | A recipe that adds a contrast step adds a light noise reduction after it. | The recipe |
| A wide field with small, crowded stars stretches well with a masked stretch. | Masked is offered as the first stretch. | The stars' sizes and how many there are |
| A background model can take a large object for sky. | Background extraction starts as **Surface** when the object fills most of the frame. | The catalog object's size on the frame |

#### Try each value on real stacks

A rule gives a direction. The number comes from pictures. Before a row
ships, its value is tried on the stacks this record already uses: the
Cat's Eye, Sh2-157, M 27 and the Heart and Soul mosaic, and on one
galaxy with a bright core and faint arms. A row whose measured value is
worse than the fixed one on any of them stays fixed.

### Checks that report a number

Each of these is a measurement Studio can show beside the step and
return through the MCP server, so a person or an assistant reads a
number in place of judging by eye.

- **A Stretch step:** the share of samples at black and at white, for
  each channel. A black point inside the sky's noise is marked.
- **A star removal:** the largest difference between the original and
  the stars screened back onto the starless picture, before either is
  changed.
- **The stars and the picture stretched apart:** the note described
  under [Before the stretch](#before-the-stretch).
- **Luminance for color:** the share of the object above 0.8.
- **A second curve under a mask:** the difference between the two
  curves at the mask's edge.

### Rejection maps from PSF Guard

A rejection map shows where a stack threw samples away, and a coverage
map shows how many frames reached each pixel. Both explain a noisy
patch or a dark hole in a stack. Seiza writes both into its stack
report (`PostStackReport::rejection_map` and `support_map`).

Built on 2026-12-15:

- PSF Guard keeps the maps beside each stack it builds, as
  `group-N-maps.json`: Seiza's block means on at most 128 by 128 cells,
  turned as the stack is turned. The stack's card shows them, and
  `GET …/stack-previews/{job}/{group}/maps` returns them. Studio's stacker
  writes the same file beside each of its stacks.
- Studio downloads the maps with a server picture's stacks and keeps them
  in the sources folder as `<job>-<group>-maps.json`, the stack's name
  with `-maps.json`. A stack read in place has its maps beside its file.
  A workspace file carries both.
- The input's **Stack** row shows the two maps under **Maps**, in gray,
  each over its range in words. A channel Studio split from a color
  camera's stack shows that stack's maps: its own color's, or the mean of
  the three for a line.

Not built: a map in a pane, with the view stretch. That needs the maps
at the stack's resolution and a plane in the picture's store. The block
means are too coarse to draw over the picture.

### What stays different from common practice

- **Mosaic panels are not corrected one at a time.** A common order is
  to remove each panel's gradient, and to correct its star shapes,
  before the panels are joined. Studio and PSF Guard stack every panel's
  frames onto one canvas for each filter and extract the background
  from the whole mosaic. That stays for now. Seiza can correct
  illumination in detector coordinates before the join, and its design
  record measures how far panels disagree on their overlaps. A
  background fitted to each panel is the step to add if seams remain.
- **No frame review in Studio.** A frame is graded in PSF Guard, or
  left out of a workspace by moving its file.

### Order to build these

1. Seiza's masked stretch on one channel:
   [theatrus/seiza#573](https://github.com/theatrus/seiza/pull/573). It
   was tried on the Sh2-140 Ha stack.
2. The Masked kind of Stretch step in Studio and in a Studio picture on
   the web. Built; see [In Studio](#in-studio). The stretch stages of a
   processing setup on the web do not offer Masked yet.
3. A plain curve that follows the luminance of red, green and blue
   calibrated together, in `seiza-compose` and in Studio. Built; see
   [On color](#on-color). The LRGB recipes' color inputs were tried as
   Masked and stay Layered, HDR; see
   [Under a luminance layer](#under-a-luminance-layer). A further
   recipe, **LRGB with a Masked stretch**, starts all four inputs as
   Masked under a Curves layer. Built; see
   [The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe).
4. The second curve under a mask, with **Match at the edge**.
5. Star removal **After the stretch**, with the unscreened stars.
   Built as **Removes stars** on the Star removal step; see
   [Star removal before or after the stretch](#star-removal-before-or-after-the-stretch).
6. Measured starting values, one row at a time, each tried on real
   stacks.
7. The checks, then the rejection maps.

### Questions still open

- Whether an **LRGB with emission lines** picture needs the same choice
  of a Masked start as
  [The LRGB with a Masked stretch recipe](#the-lrgb-with-a-masked-stretch-recipe)
  gives an LRGB picture.
- Whether the other plain kinds of stretch on calibrated red, green and
  blue should follow the luminance as Masked does.
- Settled on 2026-12-10: a second stretch is a layer that shows the
  input before its stretch; see
  [A second curve under a mask](#a-second-curve-under-a-mask).
- Whether Seiza's star removal model and each outside tool can return
  unscreened stars. Studio computes them for now.
- How Seiza's stretches are given a sky level in place of the image's
  median: a setting on each model, or a region as a Background
  extraction has.

## A third line added as light, blends that add contrast, and a luminance from the lines (2026-12-09, proposed)

This section covers narrowband pictures and a few finishing steps that
[Masked stretch, star removal after a stretch, and measured starting values](#masked-stretch-star-removal-after-a-stretch-and-measured-starting-values-2026-12-09-proposed)
leaves out. Each part says whether it is built.

Three rules of practice run through it:

- **Two lines make a picture with no green in it.** Hydrogen as red and
  oxygen as teal (HOO) need no green reduction. A third line is then
  added as colored light, only where the third line is bright.
- **Color needs room under white.** A pixel above about 0.8 has little
  room left for a hue, whatever the palette. Parts that carry color are
  stretched to stay below it, and brightness comes from a luminance.
- **A layer that is screened on adds light.** Screening a bright layer
  onto a bright picture washes both out, so each part is stretched
  darker than it would be on its own.

### A third line added as light

**Built**, as the palettes **HOO, SII in gold** and **SOO, Ha in gold**
and the recipes **Narrowband with sulfur in gold** and **Narrowband with
sulfur in gold and RGB stars**.

The recipes change no Stretch step. For a few hours on 2026-12-09 they
changed each line's first stretch to Masked, because Masked stretches
kept the bright area below 0.8 in the table below. The picture was flat,
and Masked is not the stretch this method is done with, so the user had
it taken out the same day. See
[The stretch this method is done with](#the-stretch-this-method-is-done-with).

The palette has three layers, bottom first:

| Layer | Hue | Blend | Its own steps |
|---|---|---|---|
| Ha | red (0°) | Add | none |
| OIII | teal (180°) | Add | none |
| SII | gold (47°), saturation 0.8 | Screen | **Black point** at 0.25 |

- The Black point is above where a stretch puts the sky (0.15). The
  sulfur's sky and its faintest signal are left out, so the layer adds no
  color to the picture's sky and the hydrogen stays red where the sulfur
  is weak.
- The saturation is under 1 because a fully saturated layer clips one
  channel at the layer's brightest parts.
- Gold is a start. The layer's hue is the person's to change, and orange
  suits a picture whose base is already strongly red.
- **SOO, Ha in gold** is the same with sulfur as the red and hydrogen as
  the light. It suits a field where hydrogen is everywhere and the
  sulfur shows the structure worth marking in red, such as ionization
  fronts.

A person tunes the result with three controls of the top layer: its
**Black point** (how bright the line must be to show), an **Exposure**
step of its own (how bright it is where it shows), and its opacity.

**Soft light** is not a replacement for Screen here. It darkens the
picture wherever the layer is darker than mid gray, and a layer with a
Black point is black over the whole sky: on real stacks the sky fell
from 0.15 to 0.02. Soft light suits a layer limited to the bright area
by a mask, where it adds contrast that Screen takes away.

Tried on one real set of three lines, 9574 by 6386 pixels:

| Black point | Stretch of each line | What the sulfur layer does |
|---|---|---|
| 0.25 | Layered (the start) | Gold on the rim of the bright area; the sky keeps its level |
| 0.25 | Masked | A thin gold rim; the sky keeps its level |
| 0.20 | Masked | A clear gold rim and gold filaments; the sky's red rises by 0.004 |
| 0.15 | Masked | Gold over the whole bright area and into the sky |

- 0.25 stays the start: it holds with the stretch a new picture starts
  with. The measured start in
  [Starting values measured from the lines](#starting-values-measured-from-the-lines)
  replaces it.
- Screening adds light. With the Layered stretches a picture starts
  with, 18.5% of the bright area was above 0.8, against 6.8% for the same
  picture as SHO. With a Masked stretch of each line it was 1.7%, but
  the faint parts of the picture go flat. See
  [Keep color below 0.8](#keep-color-below-08) and
  [The stretch this method is done with](#the-stretch-this-method-is-done-with).

The palette's Black point belongs to the palette, and so does the
Curves step the palette gives the line added as light
(`PaletteLayer::contrast`). Choosing a palette that gives the layer
neither removes them, and the same palette chosen again keeps the
values a person set. A Black point or a Curves step a person added to a
layer of another palette stays (`entry_of` in `palette.rs`).

#### How it differs from Foraxx

Both make gold and teal with no green to reduce.

- **SHO, Foraxx** changes which line feeds a channel, by masks made from
  the lines. Red is SII only where OIII is strong and Ha elsewhere, and
  gold appears where Ha and OIII overlap. The picture has two tones.
- **HOO, SII in gold** leaves the two-line picture as it is and adds
  light. Gold appears where the sulfur itself is bright, hydrogen alone
  stays red, and the picture has three colors.
- A weak, noisy third line suits the added light better: only its bright
  parts are added. Foraxx puts the sulfur's noise into red wherever OIII
  is strong.

#### Deepen the color of a bright center

Not built as a step; it can be done by hand today.

Multiplying a picture by itself darkens it and deepens its color, most
where it is bright. Limited to a bright center by a mask, it gives the
center the dense color the fainter outskirts already have. In Studio
that is a duplicate of the part with the **multiply** blend and a
painted or range mask. A step that does it with one Amount and a range
mask is a small addition if the duplicate proves awkward.

### Blends that add contrast: Soft light and Overlay

**Built** in `seiza-compose` (`Blend::SoftLight`, `Blend::Overlay`), on
the CPU and the GPU, and in Studio's blend menus.

- **Soft light** brightens the picture where the layer is brighter than
  mid gray and darkens it where the layer is darker, by a gentle curve
  (the W3C compositing formula).
- **Overlay** multiplies where the picture beneath is darker than mid
  gray and screens where it is brighter.
- A mid-gray layer changes nothing under either.
- Both shape the values up to SDR white and keep what is above it, as
  each formula keeps 1. A picture with HDR headroom keeps its
  highlights.

A file writes the first as `soft-light`. A menu shows **soft light**,
and a command takes either (`BlendMode::label`).

### Black point

**Built**, as an adjustment with one Amount (`Adjustment::BlackPoint` in
`seiza-compose`, **Black point** in Studio, under **Tone**).

A value at or beneath the Amount becomes black, and the values between
it and SDR white spread over the whole range. What is above SDR white
is kept. The Amount runs from 0 to 0.9.

- On one layer, it leaves only the layer's bright parts in the picture.
  This is what a layer added as light needs.
- On the picture, it darkens the sky and adds contrast.

A layer's midtones and white point need no new step: **Exposure** and
**Curves** on the layer set them.

### Keep color below 0.8

Built: the **Masked** stretch holds bright areas below white, and the
histogram of a color picture reports the share of bright pixels.

- A stretch in two passes does this on a bright nebula: a plain curve
  up to a safe value, then a Masked stretch for the rest. In Studio that
  is two Stretch steps of one input.
- Under the histogram, beside the shares clipped to black and to white,
  Studio shows **Bright**: the share of pixels with a channel above 0.8
  and none above SDR white or clipped (`Histogram::bright`). It is of
  the place the histogram reads, so of one layer when one is selected.
  It is a number to read, not a limit: stars and small cores are always
  among those pixels.
- **To build:** the same share for the color layers alone when a
  luminance layer is above them, and a mark on the canvas as the
  Clipping view marks white and black.
- A recipe whose color and brightness are separate parts starts its
  color parts so their 99.5th percentile is under 0.8.

### The stretch this method is done with

Measured 2026-12-09 and 2026-12-10, on the same real set of three
lines. One stretch for the two base lines is built as
[Linked stretches](#linked-stretches). The compressed center is built
into the gold recipes, with sulfur's contrast and oxygen's hue.
Oxygen's black point was built and then taken out on 2026-12-10, when
the fit learned to bring the two skies to one level: see
[The sky of a fitted line](#the-sky-of-a-fitted-line).

The method stretches **hydrogen and oxygen together**, as one color
image, with a plain midtones stretch, and then compresses the bright
center with a multiscale HDR step through a soft mask. Sulfur is
stretched apart from them, with high contrast and a raised black level,
before it is colored and screened on. Other pictures made the same way
use an adaptive multiscale stretch in place of the midtones stretch,
with the sky measured in a dark part of the frame. A masked stretch is
an alternative for the color image, not the usual choice.

Studio's kinds that match are **Automatic midtones**, and **Layered,
HDR**, which a picture starts with and which compresses a bright center
as the HDR step does. The first part, one stretch for the two base
lines, is a link between the two inputs' stretches.

**Why one stretch matters.** The recipes stretch each line to its own
sky level. In this set hydrogen fills the frame: its darkest 1% of
pixels is at 0.00095 and its median at 0.00137, while oxygen's frame is
nearly empty (0.00058 and 0.00074). A stretch of hydrogen alone reads
the faint hydrogen as sky and puts it at the Background, where it meets
oxygen's empty sky, and red and teal at one level make gray. One
stretch of both keeps hydrogen's faint glow well above oxygen's sky, so
the frame is red.

| What was tried | Sky (red, green, blue) | Bright area above 0.8 | Result |
|---|---|---|---|
| Each line Layered, HDR (the recipes) | 0.145, 0.149, 0.149 | 18.5% | gray sky, white center |
| Each line Masked, Background 0.15 | 0.145, 0.149, 0.149 | 1.7% | gray sky, pale center, flat |
| The same, Black point 0.13 on Ha and OIII | 0.004, 0.016, 0.020 | 1.5% | black sky, no hydrogen glow |
| Each line Masked, sky read from its darkest tenth, Background 0.10, Black point 0.07 on Ha and OIII | 0.082, 0.051, 0.059 | 1.4% | dark red glow across the frame |
| Ha and OIII alone, one Automatic midtones stretch after combining, Background 0.12 | 0.255, 0.075, 0.082 | 33.9% | red glow across the frame, center pale |
| Ha and OIII linked, each Layered, HDR; SII its own (the recipes now) | 0.176, 0.071, 0.075 | 19.4% | red glow across the frame, gold rim, center pale |
| Ha and OIII linked, each Automatic midtones; SII Layered, HDR | 0.243, 0.047, 0.059 | 27.4% | brighter red glow, center paler |
| Linked Layered, HDR, Black point 0.07 on Ha and OIII | 0.086, 0.004, 0.012 | 6.9% | sky nearly black, glow lost |
| The same, with Multiscale HDR on the part (starts at 0.5) | 0.086, 0.004, 0.012 | 4.0% | detail in the center |
| Linked Layered, HDR, Black point 0.07 on OIII alone, Multiscale HDR on the part | 0.161, 0.004, 0.012 | 4.7% | red glow, gold rim, detail in the center |
| The same, with the stars taken off each line | 0.161, 0.004, 0.012 | 20% | center pale pink, no teal anywhere |
| The same, with a Linear fit of the lines to Ha before the linked stretch, and Black point 0.15 on OIII | 0.122, 0.008, 0.016 | 4.7% | blue-white center, teal outer shells |
| The same, with Aqua's Hue at 0.5 in a Color mixer on the part, and Curves 0.5 on SII | 0.122, 0.008, 0.016 | 6.0% | pale blue center, gold kept to the ridges |
| The whole recipe with RGB stars at a Star stretch of 3 (the recipes now) | 0.133, 0.016, 0.020 | 8.2% | the same, with a restrained star field |

The fourth row reaches the glow by another route: each line's sky is
read from its darkest pixels (`background_high` written into the
steps' settings, which Studio has no control for). It is kept here
because it shows the cause, not as the way to build this.

The fifth row is the method's own order with **Stretch after
combining** on a Nebula part that shows hydrogen and oxygen and nothing
else. The sky is red, as the method's is. That choice is offered only
for a group of layers that shows a whole group of stacks, so a part with
sulfur in it stretches all three or none.

The last two rows are the whole gold recipe with hydrogen and oxygen
linked. The sky is red with sulfur in the same part, and the share of
colored pixels doubles: in the tones from 0.35 to 0.6 the mean
saturation rose from 0.34 to 0.68. The center is still too bright. A
linked Layered, HDR stretch holds it lower than Automatic midtones does,
because each input keeps its own core compression.

The rows from the eighth on were measured on 2026-12-10. A Black point
on both base lines takes the faint hydrogen out with oxygen's sky. On
oxygen alone it leaves the sky red, near where the method's own result
has it. In the tones from 0.35 to 0.6 the mean saturation is 0.79.

**Why the fit matters.** The eleventh row is the tenth with star removal
on, which is how the recipe with RGB stars runs. The center went pale
and no oxygen showed. A link keeps the two lines as far apart as they
were captured, and oxygen was captured many times fainter than
hydrogen, so its layer added almost nothing and a change of its hue
changed nothing. Linked stretches are worked out from the linked
inputs' samples together, so the faint oxygen also pulled the curve
down and hydrogen's sky ended high: 0.30 in red on a second real set.
A Linear fit of the lines to hydrogen, before the stretch, brings
oxygen to hydrogen's level. Oxygen then shows where it is the stronger
line, and the sky ends near the Background.

With the fit, oxygen's sky is at the Background and not at half of it,
so its Black point was 0.15. At 0.12 the sky kept a teal cast. That
black point made the sky red in every picture, also where the frame has
no hydrogen, and the recipes no longer set it; see
[The sky of a fitted line](#the-sky-of-a-fitted-line).

**Oxygen's hue.** With the fit the oxygen is there to move. A Color
mixer on the Nebula part with **Aqua**'s **Hue** at 0.5 gives a clean
pale blue. At 0 it stays teal, and at 1 the brightest oxygen turns
violet in patches. The step works after the blend, so hydrogen's red
is not in the way, as it was for a bluer layer.

**Sulfur's contrast.** A Curves step at 0.5 after sulfur's Black point
brought the share of gold pixels from 2.17% to 1.65% and left the
center bluer. At 1.0 the share was 1.22% and the gold was thin.

A second real set of three lines, a field of filaments with one bright
oxygen shell, gave the same with these values: sky 0.133, 0.008, 0.016,
the shell blue, and gold on sulfur's filaments.

**Built:**

- One stretch for the two base lines, as a link the gold recipes make
  (`RecipeSteps::LinkedBaseLines`). The link is the recipe's: another
  recipe ends it, unless a person changed which inputs are linked.
- A Linear fit of the lines to hydrogen, which the gold recipes add
  before the link (`Document::add_linear_fit`). The fit stays when
  another recipe is chosen: lines stretched apart come out the same with
  it as without it, which an export of the SHO recipe with and without
  the fit confirmed to the last digit measured.
- No black point on either base line. The **HOO, SII in gold** palette
  gave oxygen's layer one of 0.15 until 2026-12-10. The fit now brings
  oxygen's sky to hydrogen's, so the two add to a neutral sky.
- A Curves step at 0.5 on the line added as light, after its Black
  point, as part of the two gold palettes.
- A Color mixer step on the Nebula part with **Aqua**'s **Hue** at 0.5,
  which the gold recipes add.
- A Multiscale HDR step on the Nebula part, at a new step's values but
  for **Starts at**, which is 0.5. The step has no mask: it compresses
  only what is brighter than where it starts, which in a narrowband
  picture is the center.
- Stars off each line and RGB stars screened on last, which the recipe
  with RGB stars already did. Tried with star removal on 2026-12-10:
  with a Star stretch of 5, the starting value, the stars crowd the
  frame (28.9% of the bright area above 0.8); at 2.5 they do not.
- A Star stretch that starts at 3 when a recipe puts stars over a part
  that shows a narrowband stack (`STAR_STRETCH_OVER_NEBULA`). On both
  real sets 3 gave a restrained star field and 5 covered the nebula. A
  Star stretch the picture already has keeps its Amount.

**To build:**

1. A starting Star stretch measured from how crowded the field is, in
   place of the fixed 3.
2. A hue of 195° on the oxygen layer was tried before the fit and turned
   the center violet, because hydrogen's red and that blue add to
   magenta where both are bright. Whether the Color mixer step should
   be limited to the oxygen-rich tones by a mask is still to try.

**Two faults found and fixed (2026-12-09).** The first try at the
fifth row gave a canvas that did not match its export, and three exports with
three Background values that were the same picture.

- A group's own Output stretch was drawn nowhere. The scene resolved
  only the Output stretches of adjustment layers, so the step
  **Stretch after combining** adds to the group was skipped without a
  word, and an export was the linear picture. The scene now resolves a
  layer's or a group's own Output stretch from samples of that layer or
  of the group's members (`stretches_sampled_beneath`, `beneath_views`).
- The canvas drew an input with no Stretch step that is on with the
  view stretch, even under an Output stretch, and sampled it that way
  for the stretch. The picture was stretched twice on the canvas and
  once in a file. A view now plans no stretch for such an input
  (`PlannedStretch::Linear`), and the samples a stretch is resolved
  from are read with no view stretch. An input alone, or one no Output
  stretch covers, is still drawn with the view stretch.

### Linked stretches

**Built 2026-12-09.** Any inputs can share one stretch, without being
combined first.

A first stretch is resolved from its input's samples: its range and its
sky level are that input's. Linked inputs are resolved from their
samples together, so one range and one sky level serve them all, and an
input that is brighter everywhere stays brighter. This is the stretch of
a color image made from linear channels, for inputs that are still
apart.

**In the document.** Each linked input's first Stretch step lists the
group, itself included (`StepRecord::linked_inputs`,
`studio/stretch_links.rs`).

- `Document::stretch_links` gives the groups. An input is in a group
  while its first Stretch step is on and lists the group; a group has
  two or more inputs.
- `link_stretches` links inputs and gives every one the settings of the
  first input given: the kind of stretch, its settings, the sky floor
  and the core compression. An input already linked leaves its old
  group.
- `set_step_settings` on a linked step copies the new settings to the
  others (`follow_linked_stretch`), so the linked steps stay the same.
- `unlink_stretch` takes one input out. The input keeps its settings.
- History words the change once for the group: “Linked the stretches
  of Ha and OIII”, “Unlinked the stretch of SII”.

**Drawn.** `BandState::link` carries the group's number to the band
analysis. `Bands::stretches` pools the samples of bands with one number,
as it does for red, green and blue that color calibration matched, and
`range_reach` reads the same pooled range.

- A view of one linked input reads the other inputs' samples as well
  (`scene_sampled_at`), so an input alone is drawn as it is in the
  picture.
- A plane made from a band's samples, such as reduced stars or the
  luminance of calibrated color, is kept under the state without the
  link (`BandState::samples_state`), so linking does not make it again.
- Linked inputs share a range and a sky level only. Each keeps its own
  local maps for a layered stretch and its own brightest sample for a
  masked one, where calibrated red, green and blue share a luminance.

**In the app.** An input's first Stretch step has **Link with**: one
button for each other input, on while that input is linked. The control
socket has `link_stretches` and `unlink_stretch`, and `stretch_links`
in `state`; the MCP server has `studio_link_stretches` and
`studio_unlink_stretch`.

**Limits.**

- Red, green and blue that color calibration matched stay in that
  group. A link that includes one of them does not change how it is
  stretched.
- Only an input's first Stretch step is linked. An Output stretch is
  not.
- The stars a tool took out of an input are stretched as their input,
  linked or not.

**Decided 2026-12-10:** a link stays a list on each linked step, with
the settings copied so the steps stay equal. It does not become one
Stretch step for a group of inputs. Each input keeps a Stretch step of
its own under it in the tree, and unlinking leaves that step as it is.

**Questions on how to generalize:**

- Whether calibration's link of red, green and blue becomes the same
  record, so a person sees it under **Link with** and can take an input
  out.
- Whether linked inputs that are not a color image should share a
  luminance for a layered or a masked stretch.
- Whether the tree marks linked inputs.
- Whether **Stretch**: **After combining** stays a separate choice. It
  differs in what is stretched: the combined image, with the layers'
  colors and blends already applied.

### A luminance made from the lines

Both forms are built (2026-12-10): hydrogen alone as luminance, and the
weighted sum of the lines as an input of its own. In the app the sum is
called a **synthetic luminance**, the usual name for it; "from its
lines" is not a phrase people use.

A narrowband picture has no luminance stack. One made from its lines
carries the brightness, so the color parts can stay dark and be
smoothed more than the detail would allow.

**Hydrogen alone.** The part **Luminance from Ha**
(`PartKind::LineLuminance`) shows Ha in white with the luminance blend
at an opacity of 0.7, and the recipe **Narrowband with hydrogen as
luminance** is the Nebula part under it. The part shows Ha as its own
Stretch step leaves it, so the luminance is as bright as hydrogen's
color layer, not brighter. A person gives the part an adjustment of its
own for more.

**The weighted sum.** The sum is an input, `ha@sum` (`Made::Sum`; set 2
of a picture's stacks has `ha.2@sum`), shown as **Synthetic luminance**.
It is named for hydrogen, whose level it is brought to, and needs Ha
and at least one of OIII and SII.

- A Linear step, **Weighted sum** (`flow_operations::LINE_SUM`), whose
  band is the input it makes, holds the settings: **Weights**,
  **Measured** or **Set by hand**, and a weight for each line.
- Preparing the store makes the plane after every other Linear step and
  after continuum subtraction, from each line's last linear state
  (`Run::sum_lines` in `channels.rs`). The sum is therefore starless
  when the lines' stars were removed, and as clean as the lines' noise
  reduction leaves them. No tool runs on the sum, and no Linear step
  for every input is listed under it.
- `crate::line_sum` measures each line from the medians of blocks of
  8 by 8 pixels: the sky is the level a twentieth of the blocks are
  under, the signal is the level a hundredth are above, less the sky,
  and the noise comes from the differences between neighboring pixels.
  A star that covers less than half a block does not move a median, so
  a field full of stars measures as its sky and its nebula.
- **Each line's sky level is subtracted first**, and each line is
  scaled so its signal equals hydrogen's. A bright sky in one line,
  added to the sum, would lower the contrast of every faint feature of
  the others. The sum keeps hydrogen's sky level.
- Measured weights are each line's signal over its noise, as shares of
  1. No line is dropped automatically: a person sets a weight to 0.
  Weights set by hand start at 0.45 Ha, 0.45 OIII and 0.1 SII.
- The store's key for the sum follows the step's settings and each
  line's own steps (`channel_keys`), and a line the sum adds keeps its
  last state (`bakes_last_state`).
- The record beside the store keeps how each sum was made
  (`line_sums`), and the step's controls show it: each line's weight
  and signal over noise.
- The sum has its own Stretch step, of the kind every input starts
  with, so its sky is as bright as the colors' beneath it.
- The part **Synthetic luminance** (`PartKind::LineSumLuminance`) shows
  the sum in white with the luminance blend at an opacity of 0.7, and
  adds the input, its step and its stretch when the picture lacks them
  (`Document::add_line_sum`). The recipes **Narrowband with a synthetic
  luminance** and **Narrowband with a synthetic luminance and RGB
  stars** are the Nebula part under it. A recipe that does not show the
  sum removes the input and its steps (`remove_line_sum`).
- A layer that shows the sum counts as showing its lines when the app
  separates stars for a stars part, so star removal goes on the lines
  and never on the sum.

**Tried on two real sets of three lines**, lines only, with the palette
each picture starts with. The share is of the bright area above 0.8.

| | First set | Second set |
|---|---|---|
| Narrowband alone | 6.8% | 14.2% |
| Hydrogen as luminance | 16.8% | 12.2% |
| Synthetic luminance, measured weights | 17.8% | 18.4% |
| The same, weights by hand at 0.45, 0.45, 0.1 | 18.0% | 17.7% |
| The same, measured weights, a Masked stretch on the sum | 3.0% | 9.8% |

- The sky stayed neutral at 0.149 in every row but the Masked one.
- Measured weights on the first set were Ha 0.45, OIII 0.44, SII 0.11
  (signal over noise 157, 151 and 38): near the weights a person
  starts from. On the second set, a field full of stars around a small
  object, they were Ha 0.31, OIII 0.28, SII 0.41 (55, 49 and 71).
- With the stars removed from the lines first, the first set measured
  Ha 0.59, OIII 0.28, SII 0.13 (301, 145 and 66).
- In the second set the synthetic luminance kept an arc that shines in
  oxygen brighter than hydrogen as luminance did.
- **A Masked stretch on the sum was tried as the starting stretch and
  dropped.** It left the picture darker than the color alone, because
  it holds the brightest light below white. The stretch every input
  starts with made the luminance as bright as hydrogen's.

**Limits.**

- No tool runs on the sum. Deconvolution of the luminance alone, with
  none on the color lines, needs a tool step that reads the sum.
- A layered stretch of the sum is drawn from its samples each time; the
  store does not hold the sum stretched, as it does for a stack.
- The sum adds each line as stacked and processed, not the line with
  its continuum subtracted.
- The measured weights of the second set were not checked against how
  the picture looks at each weight.
- Raising the color part's Black point at the same time, which brings
  back the saturation a brighter picture loses, is left to a person.

### A super luminance, and a luminance from red, green and blue

**As built.** The Weighted sum step makes three kinds of sum input,
each named for the stack whose level the sum has (`flow::sum_input`,
`line_sum::Kind`):

| Input | Adds | Shown as |
|---|---|---|
| `ha@sum` | Ha, OIII and SII | **Synthetic luminance** |
| `luminance@sum` | luminance, red, green and blue of its set | **Super luminance** |
| `red@sum` | red, green and blue, for a set with no luminance stack | **Synthetic luminance from RGB** |

- `flow::sum_inputs` lists what a sum adds, and needs the stack the sum
  is named for and one more. `Document::add_sum` and `remove_sum` add
  and remove any of the three; the narrowband functions call them.
- The parts **Super luminance** (`PartKind::SuperLuminance`) and
  **Synthetic luminance from RGB** (`PartKind::ColorSumLuminance`) show
  the sum in white with the luminance blend at full opacity, as the
  Luminance part shows a luminance stack. The second fits only a
  picture with no luminance stack. The recipes are **LRGB with a super
  luminance** and **RGB with a synthetic luminance**: the Color part
  under the sum's part.
- **Each stack is matched to the stack the sum is named for**
  (`line_sum::fitted`). The gain is the light above the local sky in
  that stack over the light above the local sky in the stack being
  matched, added up over pixels more than 20 standard deviations of
  noise above the median of their 64 by 64 tile and under a quarter of
  the stack's brightest light (`bright_light_fit`). The offset brings
  the two skies together (`linear_fit::sky_levels`). A stack with too
  little bright light, as one with its stars removed has, is fitted
  through its sky and faint light with `linear_fit::fit_images`.
- Measured weights are one over each matched stack's noise squared, as
  shares of 1: the weights that leave the least noise in the sum
  (`least_noise_weights`). Weights set by hand start at 0.4 luminance
  and 0.2 for each color.
- The sum is held at the brightest sample of the stack it is named for
  (`hold_under_brightest`). Where luminance is saturated and a color is
  not, the color at luminance's brightness is above anything luminance
  holds.
- The step's controls list a weight for each input the sum adds
  (`Shown::SumOf`, `ControlContext::sum_level`), and the record beside
  the store keeps the weights and how the sum's noise compares with
  the stack it is named for.

**Why the gain is not Linear fit's.** The first build fitted each stack
with `fit_images`, the line the Linear fit step uses. That line is found
without the pixels far from it, which leaves stars out, and what
remains in a field of stars and empty sky is the sky's gradient. On one
real field of luminance, red, green and blue, 9576 by 6388 pixels, the
gains came out at 2.86, 3.51 and 3.60 where the stars' light gives
4.09, 5.57 and 7.60. The sum kept 0.75 of the luminance stack's star
light, and the weights and the reported noise were too favorable to
the colors. Two more ways were tried on the same field and dropped: a
ratio of all light above the image's sky, which a sloping sky inflates,
and the slope of differences between pixels 8 apart, which partly
saturated star cores and differences in star shape pulled to 3.10, 4.28
and 3.97.

**Tried on that field**, with the gain as built:

| | Measured |
|---|---|
| Gains of red, green and blue | 4.00, 5.72, 8.03 |
| Weights of luminance, red, green and blue | 0.54, 0.24, 0.18, 0.04 |
| The sum's light over the luminance stack's, faint to bright stars | 1.00, 1.00, 1.03 |
| The sum's sky over the luminance stack's | 1034.7 against 1033.0 |
| The sum's noise over the luminance stack's, as reported | 0.73 |
| The same, measured in five tiles of sky | 0.77 to 0.87 |
| The sky's noise in the exported picture over the **LRGB** recipe's, at the same sky level and the same brightest percent | 0.82 |

**Limits.**

- A sum weighted for the least noise is not the luminance stack with
  less noise. With the weights above, light only red counts 1.5 times
  what it does in the luminance stack and light only blue 0.84 times.
  Stars keep their brightness. The guide says so and points to weights
  set by hand.
- The reported noise assumes the stacks' noise is independent and
  reads it from neighboring pixels, which registration smooths. The
  tiles measured a smaller gain than the report.
- A color stack with softer stars than the luminance stack softens the
  sum's stars. Nothing measures star size before the sum is made.
- The weights are for the whole image, not for each pixel.
- The limits of the narrowband sum hold here too: no tool runs on the
  sum, and a layered stretch of it is drawn from its samples each
  time.
- Not compared with a reference result made in another program.

### A high pass under Overlay, and a glow

Glow is built (2026-12-10), and so is a scale for Texture and Clarity in
place of the high pass. Both need a blurred copy of the picture so far.

- **High pass:** the picture less its blurred copy, around mid gray,
  blended back with Overlay or Soft light. With a small radius it
  sharpens the finest detail; with a large one it adds local contrast.
  A range mask keeps it off the sky.
- **Glow:** the blurred copy, above a black point, screened back on. In
  a field crowded with stars, a large radius blurs the faint stars away
  and keeps a halo for each bright one, so the bright stars stand out
  from the rest. On a starless nebula a little of it softens harsh
  detail. It belongs on the starless layers: on stars it draws halos
  everywhere.

What Seiza has for them today:

- **Unsharp mask** reads a Gaussian of up to 8 pixels. That covers a
  high pass for the finest detail and nothing wider.
- **Tone's Texture and Clarity** raise contrast against the mean of a
  square window, at a fine and a wide scale. They are a high pass under
  a contrast blend in all but name. Their window sizes were fixed when
  this was written.
- **Multiscale HDR** reads the means of a wide and a fine window too.

So a High pass step is worth building only if Texture and Clarity prove
too coarse a choice of scale. The first thing to try was a **Scale**
setting on them, and that is built; see
[Dark structure and the size of detail](#dark-structure-and-the-size-of-detail).
The High pass step is not.

**Glow as built.** `seiza_compose::glow::Glow` is a finishing step with
an Amount, a Radius and a Black point, and Studio's **Glow** step sets
the three.

- Each channel above the Black point, scaled as a Black point step
  scales it, is blurred by a Gaussian of Radius pixels and added by a
  screen blend at the Amount's opacity. A value from 0 to 1 stays there.
  A value above SDR white is left as it is and gives the glow what white
  gives it.
- The Radius is the Gaussian's standard deviation, from 1 to 64 pixels.
  64 is the widest Gaussian the GPU's window passes read in full at the
  picture's own size, and its light reaches about 250 pixels. The step
  uses the Unsharp mask's Gaussian passes, on red, green and blue in
  place of the luminance.
- The CPU render reads the Gaussian's reach around each tile, so a
  pixel is the same in any tiling. The GPU blurs at a half, a quarter
  or an eighth of the drawn size where the Gaussian is wider in drawn
  pixels than a pass reads, which happens only zoomed in, and while a
  canvas redraws during an edit. On a test picture the two differ by
  less than 0.0007.
- A view shows the glow of what it draws, as a Multiscale HDR step's
  windows do. An export has the whole picture's.
- A new step has an Amount of 0 and changes nothing, as a new Unsharp
  mask does.
- It is a picture step, and **Applies to** limits it to a part. The
  guide says to choose a part without stars.

Tried on one real set of three lines, 9574 by 6386 pixels, on the
Nebula part the gold recipe makes, under RGB stars:

| Amount | Radius | Black point | Sky (red, green, blue) | Bright area above 0.8 |
|---|---|---|---|---|
| 0 | 20 | 0.25 | 0.133, 0.016, 0.020 | 8.2% |
| 0.3 | 20 | 0.25 | 0.133, 0.016, 0.020 | 19.6% |
| 0.5 | 64 | 0.5 | 0.133, 0.016, 0.020 | 22.1% |
| 1.0 | 64 | 0.6 | 0.133, 0.016, 0.020 | 27.0% |

- The sky keeps its level at every setting, and the stars above the
  part are unchanged. The nebula gains light and its edge softens.
- Glow adds light, so it works against
  [Keep color below 0.8](#keep-color-below-08): 0.3 more than doubled
  the share of the bright area above 0.8. That is why a new step starts
  at 0 and no recipe adds one.
- A full-size JPEG export took 37 s with the step at 0 and the same at a
  Radius of 20. At 64 it took one to one and a half minutes longer,
  measured while the computer ran other work. The CPU sums every sample
  of the Gaussian afresh. If that proves too slow, the CPU can blur a
  reduced copy as the GPU does, at the cost of tiles that no longer
  match to the bit.

### A narrowband core in a broadband picture

Built 2026-12-10, with a mask from the stretched color picture. The mask
from the measured saturation is proposed.

**Built:** the recipe **RGB with a narrowband core**
(`RecipeSteps::NebulaInBrightCore`) is the Color part, a Nebula part
with the **HOO, red and teal** palette, and the RGB stars. The Nebula
part is behind a shared mask named **Bright core**: the product of the
stretched red, green and blue, with no shaping, smoothed by 32 pixels.
The mask is 0.73 where each of the three is 0.9 and 0.13 where each is
0.5. It records the part it was made for and no palette slots, so a
palette leaves it alone and another recipe removes it.

Tried on a real set of three color stacks and two lines whose center is
not burnt out, so only the mask was checked: with the Nebula part shown
and hidden, the picture changed by 0.005 on average where the color
picture's darkest channel is under 0.3, and by 0.084 where it is between
0.7 and 0.85. It has not been tried on a picture with a white center.

A long broadband exposure of a very bright nebula has no detail left in
its core. Narrowband frames of the same field, which pass far less
light, still have it.

- The narrowband part is HOO with hues chosen to match the broadband
  colors of the same gas: hydrogen toward red and pink, oxygen toward
  blue-green. A third line may be added as light.
- It shows only in the core, through a mask of where the broadband
  picture is near white, smoothed widely so no edge shows.
- Studio already measures where an input is saturated, for continuum
  subtraction. The same measurement, widened and smoothed, starts the
  mask. A person paints the rest.

The recipe **Broadband with a narrowband core** is the Color part, a
Nebula part above it behind that mask, and the RGB stars on top.

### Linear fit: which line is the reference

The choice is built (2026-12-10): a Linear fit step has a **Fit to**
setting (`reference` in its settings, `fit_reference` in `flow.rs`). A
step with none fits to the group's middle input, green or H-alpha, as
every step did before, so a picture made earlier prepares the same. The
gold recipes write `ha`. A reference the picture lacks falls back to
the usual one. The control offers the inputs of the step's own group
(`Shown::StackGroup`), in the app and on the web, where the server
sends the values a row is offered. The rest of this section is
proposed.

- Fitting the lines to one reference while they are linear makes a
  linked stretch of the combined picture keep its balance, so brightness
  can be set without changing color.
- The reference is a choice: the strongest line by default, which is
  usually Ha, and OIII when it is the stronger.
- The fit is measured on starless samples that are not saturated. In a
  flow that removes stars from each input, the fit runs after that
  removal.
- A fit is a start for the balance and adds no signal. A weak line
  brought up to the reference brings its noise up with it.

The fit is PSF Guard's own (`crate::linear_fit`) and moves to Seiza
with these two changes.

### The sky of a fitted line

Built 2026-12-10. The gold recipes started with a red sky in every
picture, also in a mosaic whose corners have no hydrogen. Two things
caused it, and both were measured on that mosaic (six stacks, 11,371 ×
7,766) from full-size exports with the stars hidden.

| The gold recipe | Sky, median of 16 × 16 blocks (red, green, blue) | Saturation in the tones 0.35 to 0.6 |
|---|---|---|
| As it was: least-squares fit, Black point 0.15 on oxygen | 0.111, 0.020, 0.024 | 0.56 |
| The same fit, oxygen's Black point off | 0.129, 0.135, 0.149 | 0.30 |
| Sky-matched fit, no Black point (the recipes now) | 0.135, 0.123, 0.133 | 0.34 |

- **Oxygen's black point.** At 0.15 it is above oxygen's whole sky, so
  the sky kept hydrogen's red and nothing else. That is right for a
  frame hydrogen fills and wrong everywhere else.
- **The fit's offset.** The least-squares line through the block means
  maps oxygen's mean to hydrogen's mean. Where hydrogen has faint light
  over most of the frame and oxygen has none, oxygen's empty sky lands
  at the level of that faint hydrogen, above hydrogen's own sky. With
  the black point off, the sky was teal for that reason (second row).

The fit now keeps the least-squares gain and takes its offset from the
two skies: `offset = reference sky − gain × channel sky`. `sky_level`
reads a sky as the level under which 2% of the block means lie, plus
2.054 times the noise of a block mean. The noise is the median absolute
difference of neighbouring blocks in a row, scaled to a standard
deviation. The correction makes an image of noise alone read its median
as its sky, so two images of the same light are fitted as before. Both
skies are read from the blocks both images have.

What this gives, and what it costs:

- The sky is neutral where both lines are empty, and faint hydrogen is
  red above it. On a second field, a faint shell bright in oxygen
  beside hydrogen clouds (9,576 × 6,388), the recipe at its starting
  values gave a sky of 0.148, 0.138, 0.144 with the stars hidden, the
  shell in blue, and gold on the sulfur ridges.
- The picture is less saturated than with the black point: gray sky
  under every tone. A Black point on the Nebula part darkens both
  lines together and keeps the sky neutral.
- A frame that hydrogen fills to its edges has no sky to read. The
  estimate then reads hydrogen's faintest light, and oxygen's sky is
  brought to that. The red glow is weaker than with the black point.
  The guide's
  [Make the sky red or neutral](../../studio/README.md#make-the-sky-red-or-neutral)
  explains how to get the red sky back. The first real set of this
  section, which is such a frame, was not exported again with the new
  fit.
- The fit is shared: a Linear fit of red, green and blue reads its
  skies the same way. Three inputs of the same light give the offsets
  they gave before, within the noise of the estimate.
- A picture with a Linear fit is fitted again when its tools next run:
  the name of the fitted state changed (`fit:` now digests `sky|…`).
  A picture made with a gold recipe before this change keeps the Black
  point on its oxygen layer until a person removes it.

### Stars colored from the lines

Built 2026-12-10, for a narrowband picture with no red, green and blue.
The green reduction and the saturation step are left to the person.

**Built:** the palette **HOO, green from both** is Ha at a hue of 18°
and OIII at 198°, both at full saturation, which add to red from Ha,
blue from OIII and green from 0.3 Ha + 0.7 OIII. The part **Stars from
Ha and OIII** (`PartKind::LineStars`) applies it to the stars of the two
inputs, screened, with one Star stretch for the group the two lines'
stars are in. The recipe **Narrowband with stars colored from Ha and
OIII** is the Nebula part under it. On the real set the stars come out
mostly white, with some orange and some blue. A Star stretch belongs to
its part: a recipe removes the Star stretch of a part it does not make.

The stars removed from Ha and OIII make a color picture of the stars:
red from Ha, blue from OIII, and green from 0.3 Ha + 0.7 OIII. Such
stars vary in color from one to the next, where the stars of an HOO
picture are all one pink. A little green reduction and a saturation
step follow.

In Studio this is a palette for a Stars part, **Stars from Ha and
OIII**, over the stars of the two inputs.

### Order of steps

These hold for the recipes above and for a person arranging steps by
hand. Studio's default order already follows the first three.

1. **While linear:** remove stars from each line, fit the lines to the
   reference, then deconvolve, then reduce noise.
2. **Deconvolve a line only where it has the signal for it.** A line
   too faint to sharpen gets noise reduction alone.
3. **Reduce noise by each line's own noise.** The weakest line takes the
   most.
4. **Green reduction comes after the stretch and after noise
   reduction.** On linear data, or on noisy data, it changes the color
   balance of the noise and not only the excess green.
5. **A stretch takes saturation away.** A small Saturation step follows
   each further stretch of a color part.
6. **Noise reduction comes before local contrast.** Multiscale HDR, a
   high pass and Tone's Clarity all raise the noise they find.
7. **Stars from another file must match the picture's orientation.** A
   star layer turned 180° against a starless picture is easy to make and
   hard to see in a crowded field. Studio compares the two plate solves
   when it has them, and says so when they differ.

### Faint light (2026-12-10)

A layered stretch places the median of an image at its Background, and
sets its black point by the lower-half noise: the spread of the samples
below the median. Measured on more than 50 real stacks, that spread is 1.1 to 1.6
times the noise of a pixel in most frames, and 2 to 12 times it where
nebulosity or a galaxy fills the frame. There the median lies in the
object, the spread measures the object's own structure, and the stretch
is weaker than the noise allows: faint light is drawn dark.

**Faint light** (`faint_light` of Seiza's `LayeredParams`, 0 to 1) moves
both numbers toward the sky: the median by its share of the way, and the
spread, on a logarithmic scale, toward that of the samples under the sky.
The sky is `seiza_stretch::sky_level`: the level 2% of the image's blocks
are under, with the blocks' noise added back. A sky at or above the
median changes nothing.

- Seiza's default is 0, and a stretch saved without the setting runs at
  0, so pictures that exist keep their look.
- A new layered stretch is written with 0.5
  (`stretch_defaults::STARTING_FAINT_LIGHT`), in PSF Studio and in PSF
  Guard's web editor.
- The scene reads each band's sky from the quarter-size plane it already
  keeps for the layered maps, in the state the stretch reads. Bands
  stretched together share the darkest of their skies, so one stretch
  still serves them all.
- A stretch of a whole image, as PSF Guard's previews and a preparation
  run it, measures the sky in Seiza.

Rendered on eight pictures at 0, 0.5 and 1: in the five that nebulosity
or a galaxy fills, 0.5 drew faint light that 0 left dark, and kept the
palette's balance. At 1, two narrowband frames turned green from edge to
edge and a bright ridge and a galaxy's middle washed out. The three that
are mostly sky looked the same at each.

### Values tried on real stacks (2026-12-10)

- **A brighter Background for a faint object**: stays 0.15. At 0.20 and
  0.25 the sky turned gray and bright cores whitened, with little more
  to see in the faint light: the stretch already scales contrast by the
  noise.
- **A luminance held at or below 0.8**: the Layered, HDR start already
  does it. Of eight pictures, 0.0% to 1.4% of the pixels are above 0.8,
  most of them stars.
- **`scale_separation` by the object's size**: no effect, as Contrast
  starts at 0.
- **Sky floor from the noise**: stays 0. Finished pictures of real
  fields have their darkest 2% at 0.01 to 0.11, and the start has it at
  0.08 to 0.14, so a person darkens the sky later. A floor of 0.07 gives
  that look at once, but clips what is under it before anything else is
  done to the picture.
- **Background extraction where the object fills the frame**: a click
  since the same day, with **Add catalog objects**
  ([A mask from the catalog](#a-mask-from-the-catalog)), which left that
  galaxy's corners dark and neutral. Doing it without a click is open.
  As tried first, the automatic surface chose
  a degree-2 polynomial for a galaxy that fills its frame, and left a
  dark ring and bright corners; a tilted plane left a clean sky. In a
  field of nebulosity it removed part of the nebulosity. In three other
  pictures the two looked alike. Leftover vignetting has the same shape
  as a centered object, so the shape alone cannot tell them apart, and a
  plane would leave the vignetting in.

### Starting values measured from the lines

Proposed. Each is a value Studio can set when a recipe is chosen, and a
person can change.

| What | Measured from | Start |
|---|---|---|
| Which two lines are the base and which is the light | each line's signal above its sky, and how much of the third line's structure the other two lack | Ha and OIII as the base, unless SII has stronger structure than Ha |
| The reference of the Linear fit | each line's signal above its sky | the strongest line |
| The Black point of the line added as light | that line's sky level and noise after its stretch | the sky level plus three times the noise |
| Noise reduction of each line | each line's noise | more for a noisier line |
| Whether a line is deconvolved | the line's signal over its noise | off under a floor to be found on real stacks |
| The weights of the luminance from the lines | each line's signal over its noise, built | a line leaves the sum when it would lower the sum's signal over noise, not built |

### Order to build these

1. Soft light, Overlay and Black point, in Seiza and Studio. Built.
2. The palettes and recipes that add a third line as light. Built.
3. One stretch for the two base lines. Built as
   [Linked stretches](#linked-stretches), with the fit before it, the
   center, oxygen's hue, and sulfur's contrast: see
   [The stretch this method is done with](#the-stretch-this-method-is-done-with).
4. The luminance from the lines. Built: hydrogen alone as luminance,
   and the weighted sum of the lines as an input of its own, the
   synthetic luminance.
5. Glow, in Seiza and Studio. Built, as is a scale for Texture and
   Clarity.
6. The reference of the Linear fit. Built as **Fit to**. The fit in
   Seiza, on starless samples that are not saturated, is left.
7. Stars colored from the lines. Built.
8. The narrowband core in a broadband picture. Built, with a mask from
   the stretched color picture.
9. The orientation check, and the measured starting values, one row at
   a time, each tried on real stacks. The share above 0.8 is built.

### Questions still open

- Whether the Black point of a line added as light should follow the
  line's measured sky from the start, or stay at 0.25 until a person
  asks.
- How linked stretches should generalize further. Copies kept equal
  are decided; see the remaining questions under
  [Linked stretches](#linked-stretches).
- Whether a new picture should protect the catalog's objects from its
  background extraction without a click. It would have to plate solve
  the first stack before the background is extracted. See
  [Values tried on real stacks](#values-tried-on-real-stacks-2026-12-10).
- Whether the gold recipes should offer the red sky as a choice, for a
  frame hydrogen fills, instead of leaving it to a Black point a person
  adds to the oxygen layer.
- Whether deepening a bright center by multiplying needs a step of its
  own.
- Whether a line should leave the synthetic luminance by itself when
  its weight would lower the sum's signal over noise, and whether the
  measured weights should be read from star-free samples only.
- Whether a recipe should add a Glow step, and at what values. It is a
  picture step a person adds today.

## Empty edges of a stack (2026-12-10)

A stack does not always fill its frame. A mosaic has ragged sides, a
rotated field has empty corners, and a dithered stack has a rim few
frames reached. PSF Guard and PSF Studio record such a pixel as having
no sample (`NaN`). Many other programs write 0 there, and PSF Studio
used to read those zeros as dark sky: the stretches, the background fit,
the Linear fit and the weights measured them, the tools worked on them,
and the automatic crop kept them.

### Built

- **Finding them** (`empty_edges::find` in `psf-studio-core`). A pixel is
  blank when it is 0 or not finite. An empty edge is a solid area of
  blank pixels, at least 64 of them with every neighbor blank, that
  reaches the border of the stack, with the blank rim beside it. Whole
  blank rows and columns at the border count, so a border one pixel wide
  is found, and so does any straight run of blank pixels from the border
  through the area found, so a wedge is followed to its thin end. Sky
  that a program clipped to 0 is scattered, has no solid area and stays.
  A stack that would be all edge is left alone.
- **Leaving them out** (`RegisteredChannels::prepare_on`). Each stack's
  empty edges are set to `NaN` as the stack is opened. Every later step
  already skips a pixel without a sample: the measurements, the tools,
  which are given the stack's median there and lose the pixel again in
  their result, registration, and Seiza's inscribed crop. A stack whose
  zeros were changed is registered from a copy filled with its median,
  and its kept tool results get a different revision, so a result made
  from the zero-edged read is not reused. A stars file and a kept tool
  result take the stack's missing pixels when they are placed.
- **A stretch baked into the store** (`color::stretch_for_display`,
  `DisplayStretch::apply`). Seiza's stretches write 0 for a sample that
  is not finite. The `@stretched` planes now have no sample where the
  linear plane has none, so a later measurement of them does not count
  the edge as sky either.
- **The choice.** The Sources stage's **Channel stack** step has one
  setting, `empty_edges`: `leave_out`, which a stack starts with, or
  `keep`. A kept stack adds an entry at the head
  of its input's program (`input_program`), so the store's key, the
  input's key and the app's comparison of what needs a run all follow
  it. The default adds nothing: a store prepared before the choice
  existed still matches its document.
- **What was found.** The prepared record keeps `empty_edges`, the share
  of each stack that is empty edge, for the stacks that have any. The
  Stack row of an input shows it. The run's report lists a stack only
  when zeros were changed.
- **A color's stacks are drawn together**, by Seiza's compositor
  (`Cover::EachLayer`, with `Bands::drawn_together` choosing the lists).
  See "Where the rule lives".
- **Stores prepared earlier.** A record without `empty_edges` is from
  before this change. When such a store has a stack with an empty edge
  of zeros, read from the store at a quarter of its size
  (`prepare::zero_edges_were_read_as_sky`), the app marks its stacks as
  changed and the picture is prepared again.

### Checked on a real mosaic

A six-panel narrowband mosaic from PSF Guard, about 11,400 × 7,800
pixels, has no sample on 3.4% to 3.8% of each stack. Copies with those
pixels written as 0 were opened beside the originals.

| | Automatic crop (x, y, width, height) | Of the object above 0.8 |
|---|---|---|
| Originals | 271, 343, 11102, 7263 | 7.2% |
| Zero-filled, edges left out | 271, 343, 11102, 7263 | 7.2% |
| Zero-filled, edges kept | 37, 68, 11396, 7682 | 9.5% |

With the edges left out, the zero-filled copies give the picture the
originals give. With them kept, the crop takes in the black edges and
the stretches come out brighter, because the zeros pull the measured
sky down.

### Limits

- An edge filled with a value other than 0 is not found: a pedestal, or
  the noise that another program's gradient removal leaves there.
- A solid area of zeros that does not reach the border stays.
- Light added from another color is drawn wherever it has samples, also
  where the picture beneath has none: hydrogen wider than the red, green
  and blue it is added to shows red there.
- On the canvas an input's tiles are read with a linear filter. Between
  a pixel with a sample and one without, a layer ends within the pixel
  that has one, so zoomed in past 100% the edge of a layer is up to half
  a pixel inside the edge an export gives.
- Seiza's GPU compositor checks up to eight inputs for a layer
  (`MAX_LAYER_NEEDS`). A layer that needs more is drawn where the first
  eight have samples, and the scene lists it as left out.

### Where the rule lives

Each input keeps its own missing samples: the store holds them as `NaN`,
and nothing at preparation narrows one stack by another. The picture
decides what to draw there, in Seiza's compositor, so the CPU render (an
export, PSF Guard's server) and the GPU canvas apply one rule.

- Studio's pictures have Seiza's cover `Cover::EachLayer`
  (`canvas::picture`). A layer is drawn where its own input has a
  sample, so stars, a line added to a broadband picture, or an image
  placed from a file leave the rest of the picture whole where they end.
- The scene lists the tile channels that are drawn together
  (`Scene::together`, from `Bands::drawn_together`). The channels of one
  color's stacks, and of what tools made from them, make a list when the
  visible layers show at least two of the color's stacks: red, green and
  blue are one color, the narrowband lines another, each set of stacks
  on its own. Seiza leaves out every layer of a list where any channel
  in it has no sample. A pixel that only some of a color's stacks reach
  was drawn from those alone, in the wrong color: teal where an SHO
  picture lacks SII. It is now black.
- Only the layers a view shows count. A hidden layer's stack does not
  narrow the others, and an input viewed alone is drawn wherever it has
  samples.
- A layer blended as **Luminance** is in every list, so a luminance and
  the color beneath it are drawn together.
- `StoreSource::read` and the planes worked out from the store give
  Seiza's CPU render a missing sample as `NaN`. The canvas's tiles hold
  `NO_SAMPLE`, a value below 0, there, which Seiza's GPU compositor
  reads as 0 and leaves a layer out by.

Before this, both gave Seiza 0 for a missing sample, and a first version
of this rule narrowed the stacks of a color when the store was prepared.
That version could not follow the layers: a stack counted whether or not
a layer showed it, and luminance was in no color.

### Proposed, not built

An **area of interest**: a rectangle or a polygon set in Picture setup
that every step works within, for a stack whose bad edge is not at 0 and
for a field a person wants to narrow before the tools run. Today the
crop is applied after every step, so a step still measures what the
crop removes.

## Gaps against common processing practice (2026-12-10)

This list compares PSF Studio and Seiza with the steps people use when
they process a deep-sky picture by hand. It
covers stacking, linear work, stretching, color, masks, stars, local
contrast, narrowband, mosaics and export. It replaces the shorter gap
lists under the two 2026-12-09 proposals as the place to look for what
is missing. Those proposals still hold each item's design.

Each row gives the technique, what Studio does today, and what is
missing. A technique that is built and described in the
[guide](../../studio/README.md) is not listed unless a part of it is
missing or unchecked.

### Setups that take several coordinated steps

A setup needs an input, steps and a layer that agree with each other.
A person can build some of these by hand in Studio today, in many
clicks. Each is a candidate for a
[partial recipe](#partial-recipes).

| Setup | What it is | Studio today | Missing |
|---|---|---|---|
| **Super luminance** | The luminance, red, green and blue stacks added into one image, each scaled to the luminance and weighted by its signal over noise. It has less noise than the luminance stack alone. Narrowband stacks are left out. It becomes the luminance of an LRGB picture. | The **Weighted sum** step makes it, as it makes the synthetic luminance of a narrowband picture. PSF Guard's previews make a super luminance through Seiza's `combine_lrgb`. | **Built on 2026-12-10**: the recipe **LRGB with a super luminance**; see [A super luminance, and a luminance from red, green and blue](#a-super-luminance-and-a-luminance-from-red-green-and-blue). |
| **Synthetic luminance from red, green and blue** | For a picture with no luminance stack: the three colors added into one image, which is sharpened, compressed and denoised as a luminance and put back over the color. | The **Weighted sum** step makes it. The other **RGB** recipes process the three colors as color only. | **Built on 2026-12-10**: the recipe **RGB with a synthetic luminance**. Not tried on real stacks. |
| **A luminance built from several stretches** | One input stretched two or three ways, such as one stretch for faint outer parts and one for the core, joined under masks into one image. | An input has one chain of stretches. **Multiscale HDR** and **Core compression** hold a core within one stretch. | **Built on 2026-12-10** for two stretches: a layer that shows the input before its stretch has a second stretch of its own, joined to the first under the layer's mask; see [A second curve under a mask](#a-second-curve-under-a-mask). A third stretch is a third such layer, added by hand. |
| **Stretch under a mask** | A further stretch that a painted or range mask keeps off the core, or off the sky, with no step at the mask's edge. | A display step takes a mask. A Stretch step of an input does not. | **Built on 2026-12-10** as a layer that shows its input before the input's stretch, with **Match at the edge**; see [A second curve under a mask](#a-second-curve-under-a-mask). |
| **Short exposures for a saturated core** | A stack of short exposures replaces a long stack where the long one is saturated, while both are linear. | Several stacks of one filter open as separate inputs. Studio measures where a stack is saturated. **RGB with a narrowband core** fills a core from narrowband. | **Built on 2026-12-10** as **Fill from** on an input's Channel stack step; see [Short exposures for a saturated core](#short-exposures-for-a-saturated-core). |
| **High pass under Overlay** | The picture less a blurred copy, blended back with Overlay or Soft light under a mask. The radius sets the size of the detail it raises. | **Unsharp mask** up to 8 pixels. Tone's **Texture** and **Clarity**. | **Built on 2026-12-10** as **Texture scale** and **Clarity scale**, in place of a High pass step; see [Dark structure and the size of detail](#dark-structure-and-the-size-of-detail). |
| **Deepen by multiplying** | The picture multiplied by itself, or by a smoothed copy, under a mask. It darkens dust lanes and gives a bright center depth. | The **Multiply** blend, and a Pixel math layer that can multiply the picture so far. | **Built on 2026-12-10** as the Pixel math template **Deepen**. The layer's opacity is its Amount, and a mask limits it. No recipe uses it. |
| **Contrast in dark structure** | Multiscale HDR applied to the inverted picture, or a step that darkens small dark features, to bring out dust against a bright background. | **Multiscale HDR** compressed bright structure only. | **Built on 2026-12-10** as **Dark structure** under **Areas** on Multiscale HDR, by darkening; inverting was tried and left out. See [Dark structure and the size of detail](#dark-structure-and-the-size-of-detail). |
| **Emission lines in a broadband picture** | Hydrogen less its continuum, colored red and screened onto the color picture. Oxygen the same in teal. | Built: **Subtract continuum**, **RGB with emission lines** and **LRGB with emission lines**. | The mask by color was built on 2026-12-10, so blue regions can keep their color under the red; see [Masks](#masks-for-the-setups). No recipe uses it yet. The result has not been compared with a reference picture. |
| **Star halos and color fringes** | The halo of a bright star made smaller or less saturated, and a blue or magenta fringe removed, without changing the rest. | Stars are a part of their own with their own stretch, saturation and green reduction. **Star reduction** shrinks stars. | The mask of the stars grown past their halos and the mask by hue were built on 2026-12-10; see [Masks](#masks-for-the-setups). The partial recipe **Less color fringing on stars** was built the same day. BlurXTerminator's **Adjust Star Halos** makes halos smaller, and Studio shows it with the tool's other settings. A step of Studio's own is not planned. |

### Single steps not built

| Step | What it does | Closest in Studio | Note |
|---|---|---|---|
| **Local histogram equalization** | Raises contrast within a window, up to a limit. Used on a core, under a mask, at a large radius. | **Multiscale HDR** and Tone's **Clarity**. | **Built on 2026-12-10** in `seiza_compose::equalize`, as the step **Local histogram equalization**. |
| **Noise reduction by scale** | Removes noise at one size of detail and leaves the others, under a mask that follows brightness. | Seiza's noise model separates pixel-scale grain from wider mottle. NoiseXTerminator is offered. | Checked on 2026-12-10: the noise model's **Grain** and **Mottle** amounts are the two sizes. Nothing more is planned. |
| **Color noise reduction** | Smooths color and leaves lightness, so a sky loses colored speckle and keeps its grain. | **Green reduction** removes one color of noise. | **Built on 2026-12-10** in `seiza_compose::color_noise`, as the step **Color noise reduction**. |
| **Add grain** | Adds noise matched to the sky's own after heavy smoothing or a repair, so the texture is even. | The Heal tool keeps the grain of what it copies. | Not built. Low priority. |
| **Clone** | Copies one area over another by hand. | The **Heal** tool. | Open question in this record. |
| **Background model from a starless copy** | The background is modeled on a copy without stars, and subtracted from the picture with its stars. | **Background extraction** runs on the input. | Check whether the extraction leaves stars out of its samples well enough that this adds nothing. |
| **A survey image as the background reference** | The gradient is measured against a sky survey's image of the field. | A person supplies the reference file. | Fetching the image was set aside on 2026-11-29. |
| **Object names over the picture** | Catalog names and outlines drawn on an export. | PSF Guard draws sky overlays on a frame. | Not in Studio. Low priority. |
| **Export at a chosen size** | A smaller copy for the web, sharpened a little after it is reduced. | Export wrote the picture's own size only. | **Built on 2026-12-10** as **Size** in the Export section: a long side of 4096, 2560 or 1600 pixels, each pixel the mean of those it covers, then Unsharp mask. |

### Masks for the setups

Studio has painted masks, range masks, gradient masks, masks of the
saturated stars, and shared masks computed from inputs by pixel math.
The four gaps listed here on 2026-12-10 were built the same day.

- **A mask by hue and saturation.** Built on 2026-12-10; see
  [A mask by color, and a mask that is grown](#a-mask-by-color-and-a-mask-that-is-grown).
- **A star mask that can be grown and blurred.** Built on 2026-12-10 as
  a shared mask of an input's removed stars, with **Grow by** and
  **Smoothing**.
- **Grow and shrink for any mask.** Built on 2026-12-10 for shared
  masks. Painted masks and range masks are not grown.
- **A mask from the catalog object's outline.** Built on 2026-12-10; see
  [A mask from the catalog](#a-mask-from-the-catalog).

#### A mask by color, and a mask that is grown

Both are settings of a shared mask, and Seiza's compositor does the
work in its CPU render and its GPU twin.

**By color.** Seiza's pixel math has `hue(r, g, b)`, in degrees on the
color wheel; `saturation(r, g, b)`, the spread of the three primaries
over the greatest; `near_hue(h, center, width, feather)`; and
`within(x, low, high, feather)`. A shared mask stores a `ColorRange`:
three inputs read as red, green and blue, a hue and a width, a range of
saturation, a range of brightness, and a softness. **Select a color**
writes the mask's pixel math from the range, so the scene, the server's
render and saved pictures read a mask by color as they read any mask.
The range stays with the mask while the pixel math is still the range's;
pixel math written by hand, or inputs or a shape chosen later, turn the
color controls off.

The brightness range was added after the first trial on one real field
of red, green and blue stacks. A range of hue and saturation alone
selected large areas of dark sky: there the three inputs differ only by
their noise, so their hue is random and their saturation is high. With
brightness from 0.25, above that picture's stretched sky, the mask of
red selected the nebula and the red stars, the starting mask of blue
selected a few blue stars and no sky, and a mask of weak color
(saturation up to 0.25, brightness from 0.30) selected the white cores
of the stars. A new range therefore starts with brightness from 0.25.
That value is fixed, not measured from the picture.

Limits:

- The mask reads the color of three inputs after their own stretches,
  not the finished picture. Color steps that run after the inputs are
  combined do not move it. A computed mask has no picture beneath it to
  read.
- Hue and saturation are those of the hexagonal color wheel (HSV), not
  the OKLab hue the **Color mixer** changes. A range of hue here and a
  range in the mixer do not select exactly the same pixels.
- The mask is computed at the size the canvas draws. A view zoomed out
  reads averaged pixels, which have less noise, so the mask there is
  cleaner than the export's.

**Grow by.** `SharedMask::grow` is a number of pixels, positive to grow
and negative to shrink, up to 32 either way. Seiza takes the greatest
(or the least) value of the mask within an octagon of that radius, in
four passes along lines, before the mask is smoothed. A pixel that no
input covers does not count. The CPU and the GPU make the same passes;
on the test field they agree to a mean difference of 3–6 × 10⁻⁵ of the
mask's range. The octagon shows around single points at large radii.

Tried on the same field with a mask of the stars removed from
luminance, through the CPU render of a 512-pixel square: the mask's
median was 0.04 as computed, 0.40 grown by 4 pixels, 0.85 grown by 8,
and 0.03 shrunk by 2. That field is crowded with stars, so 8 pixels
covers most of it.

Not done: a web control for shared masks (the web has none for any
shared mask), a tool in PSF Studio's MCP server for these settings (the
app's control socket has `add_mask`, `set_mask` and `set_mask_color`),
and a brightness floor measured from the picture's sky.

#### A mask from the catalog

A shared mask can list objects of Seiza's object catalog
(`SharedMask::objects`, an `ObjectMask`). Each object is kept in the
document as it lies on the picture: a center, two radii, a rotation and
its outlines, in picture pixels. The mask therefore needs the catalog
and the plate solve only when the objects are chosen, and the server
draws it without either.

- **Finding them** (`psf_studio_core::sky_objects::objects_on`): the
  plate solve kept with the picture's first stack places the catalog's
  objects on the picture. Studio solves the stack when nothing has.
- **Which outline.** The catalog gives some nebulae several outlines, at
  several brightnesses. The largest can cover the whole picture, which
  makes no mask. `one_outline` takes the largest group of outlines that
  covers at most 70% of the picture, counted on a grid of 40 by 40, and
  the ellipse when there is none. On one real nebula whose outermost
  outline covered the frame, it chose one of a third of that size.
- **Size** scales each object about its center, from 10% to 300%.
  **Soft edge** is a share of the object's radius.
- **Protected regions** of a Background extraction take the same
  objects, through **Add catalog objects**. PSF Guard's color previews
  keep the catalog's emission out by themselves
  (`protect_catalog_emission`). Studio does not, because the background
  is extracted before the stacks are plate solved, so there the regions
  are added by a click.

Limits: the catalog's sizes of a galaxy are those of its bright part, so
a faint halo needs a larger **Size**; a stack of small, distant objects
lists only tiny galaxies; and the web has no control for the mask,
though a server draws it.

### Short exposures for a saturated core

A Channel stack step's setting `short_exposures` names another of the
picture's stacks of the same channel. The two are joined when the
channel is read, before the empty edges and everything after them
(`psf_studio_core::short_exposures::join`).

- The scale and the offset between the two are fitted over the light
  both show below saturation, not taken from exposure times, since a
  stack's values depend on how it was normalized. The squares of the two
  stacks are sorted into steps of brightness, and a line goes through
  the steps' medians. On four real stacks, saturated by hand at four
  levels and filled from a tenth of themselves with three times the
  noise, the scale was within 0.25% wherever the two were joined. The
  first fit tried, over the bright light of the sum of the lines, was up
  to 10% off, and far off on a faint galaxy.
- The long stack's brightest light above its sky sets where the join
  is. From 25% to 50% of it the short stack takes over, with a smooth
  ramp, so a pixel the long stack clipped in a few of its frames only
  is replaced too.
- The short stack is not used, and the input's line says why, when its
  brightness cannot be fitted or when it reaches less than 1.05 times
  the brightest light of the long one.
- The stars of the short stack come with it. Its noise is higher, which
  the ramp keeps out of everything dimmer than a quarter of the core.

### Starting values and checks

These are proposed in
[Starting values measured from the picture](#starting-values-measured-from-the-picture),
[Starting values measured from the lines](#starting-values-measured-from-the-lines)
and [Checks that report a number](#checks-that-report-a-number). Built
so far: the sky a Linear fit brings together, the share of a luminance
above 0.8, and the sky a layered stretch reads
([Faint light](#faint-light-2026-12-10)). Four values were tried and stay
fixed: see
[Values tried on real stacks](#values-tried-on-real-stacks-2026-12-10).
The rest is open:

- noise reduction by each input's own noise;
- deconvolution left off a line that is too faint for it;
- a check that stars from another file have the picture's orientation;
- the share of samples at black and at white beside a Stretch step;
- a check for uneven texture: the sky's grain measured in patches, so
  a noise reduction that smoothed one area more than another is
  reported;
- a star's profile before and after a stretch, for a bright, a medium
  and a faint star.

### Stacking

Studio and PSF Guard stack with Seiza: registration, normalization,
frame weights, rejection, drizzle, mosaics, comets and a final pass for
satellite trails are built.

- **Rejection and coverage maps** are not shown; see
  [Rejection maps from PSF Guard](#rejection-maps-from-psf-guard).
- **Rejecting a marked defect.** A dust shadow that moves between
  frames is painted out of the affected frames before stacking, so the
  stack rejects it there. Not built. It belongs in PSF Guard, where
  frames are reviewed.
- **Mosaic panels are corrected together**, not one at a time; see
  [What stays different from common practice](#what-stays-different-from-common-practice).

### The new steps on real stacks

Tried on 2026-12-10 on three real pictures, in a headless render:

- **Color noise reduction** as it starts took the spread of color among
  the darker half of the pixels to 0.38, 0.50 and 0.81 of what it was.
  The picture's median brightness did not change. At full Amount with
  **Protect above** at 1, small blue stars and red knots inside a galaxy
  lost their color too.
- **Local histogram equalization** as it starts showed a galaxy's arms
  and dust more clearly, and made the sky's grain visible. The
  picture's median moved by 0.006 at most.
- **Add catalog objects**, on a galaxy that fills its frame: without a
  region, the automatic fit read the galaxy's faint arms as sky and left
  the corners purple. With the galaxy protected, the corners were dark
  and neutral.

### Built but not compared with a reference result

Only the gold recipe was compared with a finished picture of the same
data. These are built and were tried on real stacks, without such a
comparison:

- the LRGB recipes, on a galaxy with a bright core and faint arms;
- **LRGB with emission lines** and **RGB with emission lines**;
- **RGB with a narrowband core**;
- the comet recipe;
- stars colored from the lines, and RGB stars over narrowband;
- **Removes stars** set to **After the stretch**, with a layer's own
  Star removal step;
- the Linear fit's sky on a frame hydrogen fills to its edges.

### Partial recipes

Choosing a recipe replaces the picture's parts. A partial recipe adds
one setup to the picture as it is, or changes some of its steps, and
leaves the rest. Built on 2026-12-10 (`partial_recipe.rs`); the guide's
section is "Add one thing to a picture without starting again".

**The twelve that are built**, each offered only to a picture that can
take it (`Document::partial_recipe_fits`):

| Partial recipe | Change |
|---|---|
| Super luminance, Luminance, Synthetic luminance from RGB, Synthetic luminance, Hydrogen as luminance | `PartialChange::Luminance`: the picture's luminance becomes that input. |
| RGB stars, Stars from Ha and OIII, Stars on a layer of their own | `PartialChange::Stars`: the picture's stars become that part. |
| Emission lines | `PartialChange::Lines`: the lines are screened over the color. |
| Masked stretch with a Curves layer | `PartialChange::MaskedStretches`: the change the **LRGB with a Masked stretch** recipe makes to steps. |
| Second stretch for a bright core | `PartialChange::CoreStretch`: a layer in the luminance part that shows the luminance before its stretch, with a Masked stretch of its own, behind a mask of the bright core. Added on 2026-12-10 with [A second curve under a mask](#a-second-curve-under-a-mask). |
| Less color fringing on stars | `PartialChange::StarFringes`: a Color mixer step on the part that shows the stars in color, with purple and magenta at a saturation of −0.8 and blue at −0.2. |

**The rules they follow.**

- A picture that has a luminance part keeps the part, and the part's
  layer shows the new input. The part's place, blend, mask and steps
  stay. The part takes the new kind's name and starting opacity only
  while it still has the old kind's; a name or an opacity a person set
  stays.
- A sum that is new takes the settings of the first Stretch step of
  the stack it is named for, when the part showed that stack. A super
  luminance is fitted to the luminance stack, so with that stack's
  stretch the picture keeps its brightness.
- A sum that no layer shows and no mask reads after the change is
  removed with its steps, as a recipe removes one.
- A new luminance part goes right above the topmost part that is not a
  part of stars. A new stars part goes above every other part.
  **Emission lines** goes beneath the luminance part. Adjustment layers
  that were above the parts stay above them.
- A stars part replaces the parts that showed only stars. A Star
  stretch step for stars no layer shows any more is removed, and a
  layer of the stars a Star removal step put back after the stretch is
  hidden.

**Asking first.** `Document::use_partial_recipe` returns each change
it made as a sentence, with whether the change removes or replaces
something the picture had. `Document::partial_recipe_changes` runs the
same code on a copy of the document, so the list a person reads is the
list of changes that follow; a test checks this for every partial
recipe on six pictures. The app shows the list when a card or a menu
entry is clicked, with the removing and replacing changes in bold, and
changes nothing until **Make these changes**. The app keeps the list
it showed. When the picture has changed by the time of the click, and
the partial recipe would now make other changes, the click changes
nothing and the question lists the changes again
(`Studio::confirm_partial_recipe`). The whole change is one edit, so
one undo takes it back.

The record first said a partial recipe "asks before it changes a step
a person has set". The document does not record who set a step, and
recipes and a new picture's setup write step settings too, so a step a
person changed cannot be told from one PSF Studio set. The list
therefore marks every change that removes or replaces something,
whoever set it.

**Where they are offered.** Picture setup, under **Add to this
picture**; the **Recipe** menu, under the same heading; the web's
**Recipe** dialog, without the stars choices when their stars are not
inputs yet, because the page cannot run a star removal tool; the
control socket's `use_recipe` and the MCP server's `studio_use_recipe`,
which also take `preview` (the changes, and nothing changes) and `ask`
(the window shows the question and the person answers there); and the
`choose_recipe` edit command.

**Tried on one real field** of luminance, red, green and blue, in a
scratch build, on an LRGB picture whose luminance Stretch step had been
set to Masked at a Background of 0.17:

- **Super luminance** changed the luminance part in place and copied
  that stretch. Two full-size exports, before and after: the picture's
  median went from 0.1724 to 0.1728 and its 99th percentile from 0.507
  to 0.518; in the six darkest of the sampled tiles the noise after was
  0.66 to 0.91 of the noise before. Single tiles moved by up to 0.025
  in level, because the sum weights each stack by its noise and is not
  the luminance stack with less noise.
- **Emission lines** went beneath the Super luminance part, **Masked
  stretch with a Curves layer** changed red, green and blue and left
  the two stretches that were Masked already, **Luminance** put the
  stack back and removed the sum, and one undo brought the sum back
  with nothing left to run.

**Limits and what is not built.**

- A picture whose luminance part has several layers that show inputs
  is treated as having no luminance part, and gets a second one above
  it.
- The stars choices do not look at how a Star removal step that runs
  after the stretch is set up beyond hiding its stars layer.
- A partial recipe does not change the recipe the picture is recorded
  as using, so Picture setup still shows that recipe as **In use**.
- Not built: a setup that uses the mask by color (weak
  color saturated, blue kept under added hydrogen), star removal moved
  after the stretch as one choice (it is one click on each step
  today), and a person's own steps saved as a partial recipe.

### Dark structure and the size of detail

Built on 2026-12-10 in Seiza (`seiza_compose::tone` and
`seiza_compose::multiscale`) and shown by Studio and the web.

**Texture scale and Clarity scale.** They set the half-width of the window
each control reads, in pixels of the picture. A step saved without them
draws as it did, at 3 and 48 pixels.

- Clarity's scale is apart from the area that Highlights, Shadows and
  Dehaze read, so changing it leaves those three as they are.
- A wide Texture window drew a dark square around each star, because the
  star's light raises the mean of the window. Above 3 pixels the mean is
  now drawn toward the pixel where the window holds a star, and the
  squares are gone on the one real field tried. At 3 pixels Texture
  draws as it always has.

**Dark structure.** Multiscale HDR's **Areas** choice is **Bright** or
**Dark structure**. A new step, and every step saved before the choice,
is on Bright.

- Two ways were tried on one real field of 59 megapixels. Inverting the
  picture and compressing it lifted the sky to a gray haze and
  flattened the dark clouds. Darkening what is darker than its
  surroundings kept the sky and brought the clouds out, and is the one
  built.
- A pixel is multiplied by the share of its surroundings' brightness
  that it has, to a power of two and a half at full Amount. It is never
  made brighter, and its color is scaled whole.
- **Protect below** starts at 0.15. The sky of that field is 0.146 in
  the median. At full Amount and a Scale of 128, the step took it to
  0.135 and left it uneven with Protect below at 0.1, and to 0.144 and
  smooth at 0.15. Fields with a darker or brighter sky were not tried.

### Order to build the gaps

1. Super luminance, and the synthetic luminance from red, green and
   blue. Built.
2. The mask by hue and saturation, and grow and shrink for masks. Both
   are needed by three of the setups above. Built; they were moved
   ahead of partial recipes on 2026-12-10.
3. Partial recipes, with the super luminance as the first. Built;
   there are eleven with item 4's.
4. The second curve under a mask. Built, as a layer that shows its
   input before the input's stretch, with Match at the edge and an
   eleventh partial recipe.
5. A Scale for Texture and Clarity, or the High pass step, and
   Multiscale HDR on dark structure. Built: the scales, and dark
   structure.
6. Measured starting values, one at a time, each tried on real stacks.
7. The checks, then the rejection maps.
8. Local histogram equalization and color noise reduction, in Seiza
   first. Built.
9. Short exposures for a saturated core. Built.
10. The small items: export at a chosen size, which is built; add grain
    and object names, which are not.

## Status and gaps (2026-12-06)

Every item of the 2026-11-27 list is built. This list replaces it as the
current one. The first group was checked against the code and the guides on
2026-12-06. The second group is carried from earlier notes and was not
checked again.

Built since 2026-11-27, with where each is described:

- Snapshots of a picture and its whole history
  ([Keep a snapshot](../../studio/README.md#keep-a-snapshot)).
- Range masks and shared masks on steps, which the last item of the
  2026-11-27 list left out of the canvas.
- A crop tool, a Highlight tool, file layers, workspaces, gradient masks,
  white balance, unsharp mask, pixel math, mosaics and WBPP stacks.
- Spectrophotometric color calibration, and calibration before star
  removal.
- PSF Guard renders and lightly edits a Studio picture on the server with
  Studio's renderer.
- Studio on Windows and on Linux, the MCP server on Windows, and
  **Update available** when a newer release is out
  ([Update PSF Studio](../../studio/README.md#update-psf-studio)).
- ICC profiles in TIFF and PNG exports.
- Comet targets: comet stacks beside star stacks, and the **Comet over its
  stars** recipe.
- Layered highlights measured at full resolution in the background, with a
  single hot pixel left out.
- ONNX Runtime inside PSF Studio.app on Apple silicon, so the notarized
  app can load the Seiza noise and sharpen models.
- Who made each edit: History marks the MCP server's edits, and a list over
  the canvas shows them as they arrive.
- Pictures stacked from light frames in Studio (2026-12-08); see
  [Pictures from light frames](#pictures-from-light-frames-2026-12-08).

Open, checked on 2026-12-06:

- [ ] **HDR and wide gamut on Linux.** The canvas there shows SDR sRGB.
  HDR export works on every platform. macOS shows P3 and HDR. Windows shows
  HDR, and Display P3 on a display in HDR mode, through the canvas's own
  scRGB surface (checked on an HDR display on 2026-12-06).
- [ ] **PSD/PSB export.** Not started; see
  [PSD/PSB export](#psdpsb-export).
- [ ] **Updates for PSF Studio on its own.** Studio shows that a release
  is out and opens the release page. It does not install the update.
  Studio inside the PSF Guard desktop app updates with PSF Guard.
- [ ] **Names of stack sets.** A second set of stacks is numbered, such as
  “R 2 as red” and `red.2`. The labels should say what the set is, such as
  the comet stacks, an exposure length or a night. Stored input names stay
  as they are.
- [x] **Pixel math on the web.** Built on 2026-12-15. A Pixel math step's
  expressions are controls of the kind `expression` in the control schema,
  set with `set_step_setting`; the web page adds the step, writes its
  expressions and uses a template. The page's field is plain text: it has
  no coloring and no completions, which PSF Studio's editor has.
- [ ] **ONNX Runtime in the PSF Guard desktop app for macOS.** The
  notarized desktop app may refuse the downloaded runtime as Studio did.
  Not tested.

Open, carried from earlier notes and not checked again:

- [ ] **Star stretch.** Amount is drawn live. Star reduction and the HDR
  boost are still worked out as a new plane; a live boost needs a transfer
  stage in Seiza.
- [ ] **Narrowband star steps**, which run after the channels are
  resampled and normalized together.
- [ ] **A survey image as the background reference.** The person supplies
  the reference file; fetching one was set aside on 2026-11-29.

Decided not to do: a build of PSF Studio for Intel Macs (2026-12-06).

The list of what is missing against common processing practice, with
the setups still to build and the order, is
[Gaps against common processing practice](#gaps-against-common-processing-practice-2026-12-10).

Proposed on 2026-12-09: a masked stretch, star removal after a stretch
and rejection maps from PSF Guard, which are built, and starting values
measured from the picture, which are not. See
[Masked stretch, star removal after a stretch, and measured starting values](#masked-stretch-star-removal-after-a-stretch-and-measured-starting-values-2026-12-09-proposed).

## Suggested order of work

1. The investigations listed in the previous section.
2. Engine crate with documents, tiles and the command layer, used by the
   existing web UI. Output parity tests; no visible change.
3. Automatic previews and saved setups on the engine.
4. Studio: canvas, layers, live light steps, step view, history.
5. Bands and palette presets; imported masters; documents without a catalog.
6. Masks: computed first, then painted masks and manual tweaks.
7. Launch from PSF Guard, sign-in, save back; bundling in the installer.
8. MCP tools in PSF Guard and in Studio.
9. Pre-stack settings on the source node.
10. PSB export.

## Open questions

- Which heavy steps may Studio ask a server to run, given that remote use is
  otherwise limited to serving images?
- How does a saved processing setup map to a document template, so setups
  from earlier releases keep their results and cache keys?
- How are Studio releases versioned and updated next to PSF Guard, when both
  ship in one installer? Decided 2026-11-27 for macOS: Studio ships inside
  the desktop app, at `PSF Guard.app/Contents/Helpers/PSF Studio.app`, with
  the app's version. The Tauri updater replaces the whole app, so Studio
  updates with it; Studio has no updater of its own. The desktop app
  registers its Studio for `psf-studio://` links each time it starts. See
  [App and server updates](../UPDATES.md). Windows and Linux installers do
  not include Studio yet. Each release also has PSF Studio's own disk
  image, the same app, for a Mac whose PSF Guard runs on a server; it does
  not update itself yet.
- What is the smallest useful set of adjustments for the first Studio
  release?
- Are clone and heal tools wanted among the manual tweaks? They can be stored
  as strokes, but they add a second kind of painted edit.

## Sources checked

- [gpui_interop on docs.rs](https://docs.rs/gpui_interop/0.2.0)
- [longbridge/gpui-component](https://github.com/longbridge/gpui-component)
- [ag-psd (Rust port) on docs.rs](https://docs.rs/crate/ag-psd/0.1.0)
- [PhotoshopAPI](https://github.com/EmilDohne/PhotoshopAPI)
