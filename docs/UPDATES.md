# App and server updates

PSF Guard publishes two small JSON feeds with different jobs:

- `notice.json` tells browser/server and desktop users that a newer release is
  ready. It links to the release notes and can mark an update as recommended
  or required.
- `updater.json` lets the Tauri desktop app verify, download, and install a
  signed package.

The PSF Guard server reads `updates.psf-guard.com` first, then the matching file
attached to the latest GitHub release. It keeps the newer valid notice and
keeps the website copy when both describe the same release. The process caches
that result for 24 hours, refreshes once at startup and once per day, and serves
the cached result to every browser. Reloading the UI never fetches either public
feed. Tauri uses GitHub when the website updater feed is unavailable.
Browser/server mode never downloads or installs an executable. A server started
with `PSF_GUARD_UPDATE_NOTICE=off` reads neither feed and shows no notice; the
end-to-end tests run that way so a new release does not change their pages.

Each update check sends the program, its version and its operating system in
the `User-Agent` header, to both `updates.psf-guard.com` and GitHub. The system
is `macos`, `windows` or `linux`:

| Request | Example `User-Agent` |
|---|---|
| The server's check for `notice.json` | `psf-guard/0.16.0 (linux)` |
| The desktop app's check for `updater.json`, and its download | `psf-guard-desktop/0.16.0 (windows)` |
| PSF Studio's check for `notice.json` | `psf-studio/0.16.0 (macos)` |

The desktop app runs the server too, so it sends both of the first two.

## Check the running version and folders

Open **Menu › Server information** to see the running version, cache folder
and configured databases. Each database lists its ID, database file and image
folders separately. Long paths wrap, and the details scroll inside the dialog
while the heading and close controls stay visible.

Use the mouse wheel, touch, or Tab to **Server details** and press Page Down
to scroll. **Done**, Escape or the close button closes the dialog and returns
focus to the menu. Loading and connection errors appear separately for server
information and the database list; **Retry server information** and **Retry
databases** reload only the failed request.

## Notes after an upgrade

**Menu › What's new** opens the release highlights bundled with the app.
Deprecations appear first, then upgrade notes and new features. Full release
notes link to each version's GitHub release. Reading the highlights needs no
network connection.

The popup opens on the first visit to a version with bundled highlights.
**Done**, Escape, the close button and a click outside close it for that page
session. Tick **Don't show again for this version** before closing to keep it
hidden after reloads. A later version opens it again. The menu always opens
the notes, even after you hide the popup.

The browser or desktop WebView stores the last acknowledged version locally;
this choice does not follow an account to other browsers. Clearing site data
resets it. A downgrade does not reopen the automatic popup. If you skip
releases, the popup includes notes since the version you acknowledged, with
all deprecations before any feature highlights. A first visit shows only the
current version; the menu includes older bundled notes too.

Builds without highlights for their exact version do not open the popup. This
also keeps an old browser tab from announcing a server release whose notes it
does not have. Reload to load the new bundle. The menu still offers a link to
the version's full notes.

Release authors maintain `static/src/updates/highlights.json`; see
[Releasing](RELEASING.md). These installed-version notes are separate from the
newer-version notice feed described above.

## Open browser tabs

A browser tab can outlive the server build that served it. The Vite build
stamps `index.html` with `<meta name="psf-guard-build">`, a hash of the page
and every file the build wrote, and the server sends that hash in an
`X-PSF-Guard-Build` header on every reply the browser cannot keep. Replies it
may keep, such as Planning's survey images (cached for a day) and hashed
assets, carry no build: read back from the browser's cache after an update,
they would name the old one. The page also ignores the header on any reply
whose `Cache-Control` lets the browser keep it. When an API reply carries a
build other than the page's, the UI shows **PSF Guard was updated** with a
**Reload now** button, and reloads by itself the next time the user changes
views (Library, Images, Sequence, Stacks, Sky, Planning). Moving inside a view,
such as from the grid to an image, never reloads. A page with unsaved plan
edits asks first, as it does for any other way of leaving. Reloads on view
changes happen once per server build, so a cache that keeps serving the old page
cannot make it reload on every change of view. The desktop app's page ships
inside the app and never takes part.

After each successful sign-in, the browser reloads the current URL to load the
server's current UI. This also handles updates that restart the server and end
the previous session. PSF Guard checks that the browser saved the new session
before reloading. Failed sign-ins stay on the login form with an error message.

The server sends `index.html` and every other file outside `assets/` with
`Cache-Control: no-cache`, so a reload always checks for a new page. Vite puts
a content hash in each `assets/` file name, so those are cached for a year. A
request for an `assets/` file the server does not hold, which only a page from
an older build makes, gets a 404 rather than `index.html`.

## Public files

Publish these files at:

- `https://updates.psf-guard.com/notice.json`
- `https://updates.psf-guard.com/updater.json`

Use `Content-Type: application/json` and a short cache lifetime. The site
publishing job can copy the two public files from the GitHub release later; it
does not need the signing key.

The notice schema is:

```json
{
  "schema_version": 1,
  "version": "0.6.0",
  "release_url": "https://github.com/theatrus/psf-guard/releases/tag/v0.6.0",
  "summary": "Improves catalog review and stack previews.",
  "urgency": "normal",
  "minimum_supported_version": "0.5.0",
  "published_at": "2026-07-26T18:00:00Z"
}
```

`summary` is the first sentence of `docs/releases/<tag>.md`, shown on one line
in the update banner. It falls back to "A new PSF Guard release is ready."
when those notes open with something other than prose.

`urgency` may be `normal`, `recommended`, or `required`. The UI also treats the
notice as required when the installed version is older than
`minimum_supported_version`. This changes the notice style and text; it never
forces an install.

## Release flow

A `v*` tag runs `.github/workflows/release.yml`. The job:

1. signs a small probe on each runner to check the GitHub signing secrets;
2. checks that the tag matches `tauri.conf.json`;
3. builds the normal CLI and desktop packages;
4. signs stable Tauri updater payloads for Windows, macOS, and Linux;
5. requires a non-empty signature beside each payload;
6. builds `updater.json` from the three signatures;
7. builds `notice.json`; and
8. attaches both feeds and the signed payloads to the GitHub release.

On macOS the desktop app includes PSF Studio, at
`PSF Guard.app/Contents/Helpers/PSF Studio.app`. An update replaces the
whole `PSF Guard.app`, so PSF Studio updates at the same time. It has the
desktop app's version number, without a suffix such as `-dev`, which macOS
does not accept. `scripts/package-macos.sh` builds and
signs Studio, then has Tauri copy it into the app before Tauri signs and
notarizes the app. When the desktop app starts, it registers its PSF Studio
as the handler of `psf-studio://` links, so **Open in PSF Studio** opens the
copy that came with it.

Each release also has PSF Studio on its own, `PSF.Studio_<version>_aarch64.dmg`,
for a Mac whose PSF Guard runs on a server. It is the same app, notarized
and stapled by itself. It does not update itself: install the newer
image from the release. `scripts/package-studio-macos.sh` builds the image
from the app `scripts/package-macos.sh` built.

PSF Studio reads `notice.json` too, from the same two places and in the
same order, through the parser it shares with the server
(`crates/shared/psf-studio-core/src/release_notice.rs`). Studio has PSF Guard's
version number, so a newer release is a newer Studio. Studio reads the
notice once a day, on a thread of its own, and keeps the result in
`update-notice.json` in its settings folder, which every Studio window on
the computer reads. The file also stores a person's choices: whether Studio
checks, and the release whose button they hid. A window takes the lock on
`update-notice.json.lock` while it reads, changes and writes the file, so a
check that ends in one window does not write back a choice another window
changed meanwhile. When the notice is newer than the running Studio, the
top bar shows **Update available** and Settings shows the release and how
to install it: through PSF Guard's update for the Studio inside the desktop
app, or from the release page for Studio on its own. A failed read is tried
again after an hour. `PSF_STUDIO_UPDATE_NOTICE=off` turns the check off for
one run, as `PSF_GUARD_UPDATE_NOTICE=off` does for the server. See
[Update PSF Studio](../studio/README.md#update-psf-studio).

Tauri does not sign `updater.json` itself. The manifest carries one signature
for each platform payload. The app checks that signature with the public key
embedded in `tauri.conf.json` before it installs the downloaded file.

The workflow does not publish to `updates.psf-guard.com`. Keep that release
sync in a separate job or repository.

Run the feed tests with:

```bash
cd static
npm run test:release
```

## Signing key

Released apps contain only the public key from `tauri.conf.json`. The private
key and its password are stored in the local macOS Keychain under:

- `PSF Guard Tauri Updater Private Key`
- `PSF Guard Tauri Updater Password`

The release workflow reads the secrets `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` from the `release` environment. Do not add
them to the repository's own secrets, which any workflow on any branch can
read. Copy the Keychain values into the environment without printing them:

```bash
security find-generic-password -a "$USER" \
  -s "PSF Guard Tauri Updater Private Key" -w |
  gh secret set TAURI_SIGNING_PRIVATE_KEY --env release

security find-generic-password -a "$USER" \
  -s "PSF Guard Tauri Updater Password" -w |
  gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --env release
```

Do not place either private value in the repository, a release asset, or the
website sync job.
