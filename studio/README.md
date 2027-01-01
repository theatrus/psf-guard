# PSF Studio

PSF Studio is the native editor that starts from PSF Guard's channel stacks
and does the color processing as a document of layers. Its program is
`psf-studio`. The [design record](../docs/design/psf-studio.md) keeps the
decisions the code follows and the list of what is open.

PSF Studio is its own Cargo workspace. It is not part of the PSF Guard
build, because GPUI is a git dependency on Zed. Both workspaces pin the same
Rust release. The document
model, the tile store, and frame reading come from `crates/shared/psf-studio-core`,
and the code that turns a document into the picture that is drawn comes
from `crates/shared/psf-studio-scene`. Both workspaces build the two crates, so
both programs read and write the same documents and build the same picture
from one.

## Build PSF Studio

```bash
cargo build --release -p psf-studio
```

### macOS

On macOS, build the application:

```bash
./bundle-macos.sh
```

The script prints where it wrote `PSF Studio.app`. The application handles
`psf-studio://` links, which is how **Open in PSF Studio** on PSF Guard's
color stacks launches it. Move it to `/Applications` so macOS registers the
link; an application in a temporary folder is not registered.

The application's icon comes from `icons/psf-studio.svg`, PSF Guard's mark
redrawn for an editor: the same frame and star over three channels of
color. Regenerate the icons after changing it:

```bash
./generate-icons.sh
```

### Windows

Run the PSF Guard Setup EXE or MSI. Both install PSF Studio with PSF Guard
and add **PSF Studio** to the Start menu. You can also open a target from
PSF Guard with **Open in PSF Studio**. Updating PSF Guard updates Studio.

#### Build from source

Install the Visual Studio C++ build tools and a Windows SDK that includes
FXC. From this directory, build and run PSF Studio in PowerShell.

```powershell
cargo build --locked --release -p psf-studio
.\target\release\psf-studio.exe
```

To open Studio from PSF Guard's `psf-studio://` links, register the executable
for your Windows account. Run the script again if you move the executable.

```powershell
.\register-windows.ps1 -Executable .\target\release\psf-studio.exe
```

Use Ctrl+Z to undo and Ctrl+Y to redo. Drag to pan, or scroll the mouse
wheel to zoom. Hold Ctrl to zoom with a trackpad.

#### HDR and wide color on Windows

On a display in HDR mode, the canvas shows an HDR picture's highlights
brighter than white. To turn HDR mode on, open Windows Settings › System ›
Display and turn on **Use HDR**. SDR white on the canvas follows the **SDR
content brightness** setting on that page, so the canvas matches the panels
around it.

When the display shows Display P3's colors or more, and Windows converts
colors for it, the canvas maps the picture into Display P3. Windows
converts colors in HDR mode, and in SDR mode when **Automatically manage
color for apps** is on for the display, in Windows Settings › System ›
Display. Otherwise the canvas maps the picture into sRGB,
as the rest of the window is drawn. Display P3 in SDR mode has not yet
been checked on a Windows display.

The HDR canvas needs a GPU with DirectX 12. Without one, or when started
with `--output srgb8`, Studio draws the canvas in SDR sRGB and prints the
reason to the console. HDR export is available either way.

### Linux

PSF Studio runs on 64-bit Intel and AMD Linux with glibc 2.35 or later
(Ubuntu 22.04, Debian 12, Fedora 36 and later). It needs X11 or Wayland and
a Vulkan driver for your GPU. The canvas shows the picture in SDR sRGB; HDR
export is available.

Each release has two downloads for Linux:

- **`psf-studio-<version>-linux-x86_64.tar.gz`** installs Studio for your
  account. Unpack it and run its `install.sh`:

  ```bash
  tar -xzf psf-studio-*-linux-x86_64.tar.gz
  sh psf-studio-*-linux-x86_64/install.sh
  ```

  `install.sh` puts `psf-studio` and `psf-studio-mcp` in `~/.local/bin`,
  adds **PSF Studio** to your applications menu, and registers it for the
  `psf-studio://` links that **Open in PSF Studio** in PSF Guard uses. To
  install for everyone, run it as root with `PREFIX=/usr/local`.
- **`PSF-Studio-<version>-linux-x86_64.AppImage`** runs without installing.
  Make it executable and start it. It needs FUSE, which most desktop
  distributions include. The AppImage does not add **PSF Studio** to the
  applications menu or register `psf-studio://` links; use the archive for
  those, or an AppImage manager that adds AppImages to the menu.

Server tokens are kept in `tokens.json` in Studio's settings folder, which
only your account can read.

#### Build from source

Install the libraries Studio's windows are built against. On Fedora:

```bash
sudo dnf install libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel libxcb-devel vulkan-loader-devel fontconfig-devel freetype-devel
```

On Debian or Ubuntu:

```bash
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libvulkan-dev libfontconfig-dev libfreetype-dev
```

Then build the archive from the repository root:

```bash
bash scripts/package-studio-linux.sh
```

The script writes the archive to `target/release/studio-linux`. When
`appimagetool` is on your `PATH`, it also writes the AppImage there.

### Use a second display

On macOS or Windows, open a picture and click **Second window** in the top bar
or press **F11** in the main window. Move the picture window to your second
display. Choose **Follow selection**, **Final picture**, or **Pin** to choose
what it shows. The second window has its own view layout, pan, and zoom.
Click **Second window** again or close the picture window to return to one
window.

## Update PSF Studio

Studio checks once a day for a newer release. When one is out, the top bar
shows **Update available**. Click it to open Settings, which shows the new
version, the first sentence of its release notes, and how to install it:

- **PSF Studio from the PSF Guard desktop app** (macOS, or Windows) updates
  with PSF Guard. Click **Install update** when PSF Guard offers the update.
- **PSF Studio on its own** does not update itself. Click **Open the release
  page** and download the new version: the disk image on macOS, or the
  archive or the AppImage on Linux. After unpacking the archive, run its
  `install.sh` again.

Click **Hide until the next release** in Settings to remove the top bar's
button for this release. Settings still shows the release. A release marked as
required shows **Update required**, and you cannot hide it.

Studio reads the release notice that PSF Guard publishes, from
`updates.psf-guard.com` and then from the latest GitHub release. The request
includes Studio's version number and your operating system (macOS, Windows or
Linux), and nothing about your pictures. To stop
the check, set **Check for new versions** to **Off** under **About PSF
Studio** in Settings. Set `PSF_STUDIO_UPDATE_NOTICE=off` to turn the check
off for one run of Studio. Several Studio windows on one computer share the
result, kept in `update-notice.json` in Studio's settings folder.

## Open a picture

Click **Open** to see **Recent pictures** and **Browse PSF Guard…**.
On wide windows they appear side by side. In a narrow window the server
chooser comes first. **Open now** marks the current picture. When two
recent pictures have the same name, Studio shows when you last edited each one
in local time. If the times also match, it shows the filenames too.

In the editor, the line below the toolbar shows what you are editing.
While tools run, it also shows progress and **Stop**. Click the triangle
beside **Settings** to see **Activity** and **Problems**.

You can open a picture in six ways.

- In PSF Guard, open a project's stacks and click **Open *target* in PSF
  Studio** over the color stacks. A mosaic project also lists its mosaic
  there: the stacks of the whole mosaic, one for each filter.
- In PSF Studio, click **PSF Guard**, choose a server, a project and a
  target, and open it. A mosaic project's mosaic is listed first among its
  targets.
  When the target has stacks PSF Guard made and stacks WBPP made, the panel
  shows a **Stacks** column. **Stacks PSF Guard made** is selected; choose
  **Stacks WBPP made** to open the picture from WBPP's masters instead. A
  channel that only one of the two has a stack for opens from that stack.
  A picture you open again reads the stacks it was first opened from. To
  change that later, see
  [Update a picture's stacks from the server](#update-a-pictures-stacks-from-the-server).
  A new picture's **Color calibration** step starts with the filters set
  for its rig in PSF Guard; see
  [Filters](../docs/CALIBRATION_LIBRARY.md#filters). A picture made from
  stack files starts with the filters the files record.
- In PSF Studio, click **Open**, then **Add stack files…**, and add one
  stack file per channel, FITS or XISF; see
  [Start a picture from stack files](#start-a-picture-from-stack-files).
- In PSF Studio, click **Open**, then **Add folders…** under **New picture
  from light frames**, and add the folders with a target's light frames
  and calibration frames. PSF Studio stacks them; see
  [Stack light frames into a picture](#stack-light-frames-into-a-picture).
- In PSF Studio, click **Open**, then **Import workspace…**, and choose a
  workspace file; see [Move a picture to another computer](#move-a-picture-to-another-computer).
- From a terminal, run `psf-guard studio`; see `psf-guard studio --help`.

When the star catalog, the blind index or Gaia photometry is not
installed, the page shows **Not installed** with their names above the
list of pictures. Without them, a new picture is not plate solved and its
colors are not calibrated. Click **Install in Settings…**, then install a
set of [Gaia DR4 catalogs](#choose-a-smaller-or-a-bigger-set-of-gaia-dr4-catalogs),
which holds all three.
A picture opened without them shows the reason under its problems, and is
solved and calibrated the next time its tools run after the catalogs are
installed.

### A target with several stacks of one filter

A target in PSF Guard can have more than one stack of a filter, such as
H-alpha stacked from 300 s frames and again from 60 s frames. PSF Studio
opens them all. The stack with the most integrated exposure is the
filter's first input, and a new picture's layers show it. Each further
stack is an input of its own under **Inputs**, with no layer until you
add one.

PSF Studio names the stacks for the exposure length of their frames:
**Ha 300 s** and **Ha 60 s**. The layers that show a stack take its name,
as in **Ha 60 s as red**. PSF Guard records the length when **Separate
exposure groups** is on for the project; see
[Separate exposure lengths](../docs/STACKING_PREVIEWS.md#separate-exposure-lengths).

When PSF Studio has no length for every stack of a filter, or two of the
stacks have the same length, it numbers the further stacks instead:
**Ha** and **Ha 2**. Master lights made in another program are numbered,
because their lengths are not recorded. Stack files you add yourself are
not numbered: PSF Studio fuses the stacks of one filter into one input;
see [Fuse several stacks of one channel](#fuse-several-stacks-of-one-channel).

A picture saved by an earlier version shows the new names the next time
you open it. A layer you named yourself keeps its name. To give a stack a
name of your own, see [Rename a stack](#rename-a-stack).

PSF Studio prepares pictures and runs the processing tools itself; it
needs no PSF Guard program on the computer. RC-Astro's BlurXTerminator,
NoiseXTerminator and StarXTerminator run through RC-Astro's `rc-astro`
command-line program, which Studio looks for in the `PSF_GUARD_RC_ASTRO`
environment variable, on your PATH and in RC-Astro's own install folders.
The Seiza noise model, sharpen model and star removal model need no
license: see [Install catalogs and models](#install-catalogs-and-models).
The Tools controls explain why a tool cannot run, such as a missing license.

## Start a picture from stack files

1. Click **Open**.
2. Under **New picture from stack files**, click **Add stack files…** and
   choose one stacked FITS or XISF file for each filter. You can add more
   files later; a file already on the list is not added twice. When you
   have several stacks of one filter, add them all: see
   [Fuse several stacks of one channel](#fuse-several-stacks-of-one-channel).
3. Check the row Studio shows for each file:
   - **Channel** is the channel Studio read from the file's `FILTER`
     header, or from its name, such as `M42_Ha.fits`. Click another
     channel to change it. When neither the header nor the name gives a
     channel, no channel is selected and you must choose one.
   - **Split into** replaces **Channel** for a color camera's stack, a file
     with three planes. It shows how the stack is split into channels; see
     [Open a color camera's stack](#open-a-color-cameras-stack).
   - **Holds** is what the file is for its channel:
     - **A stack**: the channel's stack.
     - **Stars only**: the stars of the channel's stack, which you removed
       in another program; see
       [Use stars removed in another program](#use-stars-removed-in-another-program).
     - **A comet stack**: the channel's stack made on a comet; see
       [Open a comet from files](#open-a-comet-from-files).

     A file whose name has `stars` in it is **Stars only**, and a stack
     whose headers record its comet is **A comet stack**. Studio shows
     that as text, and you cannot change it.
   - The trash can takes the file off the list. The file itself is not
     changed.
4. Click **Open picture**.

**Open picture** is disabled while the list cannot make a picture. Studio
shows the reason above the button: a file needs a channel, two files are
the stars or the comet stacks of the same channel, a file of stars or a
comet stack has no stack of its channel on the list, or a file could not
be read.

The same files with the same choices are the same picture. Opening them
again opens that picture with its edits. A file opened as another channel,
or a color stack split another way, makes another picture.

### Fuse several stacks of one channel

When you have two or more stacks of one channel, such as an H-alpha stack
from each of two telescopes, add them all. Studio fuses them into the
channel's stack. The star catalog must be installed: see
[Install catalogs and models](#install-catalogs-and-models).

1. Add every stack file, and check each row's **Channel**. Leave **Holds**
   at **A stack**.
2. Check the note under the list. For each channel with more than one
   stack, it lists the files Studio will fuse, and shows whether the star
   catalog is installed.
3. Under **Sky in the picture**, choose what the picture covers. See
   [Choose the sky in the picture](#choose-the-sky-in-the-picture).
4. Click **Open picture**.

Studio plate solves each of the channel's stacks and fuses them with Seiza,
as it fuses the stacks of
[lights from several telescopes](#stack-lights-from-several-telescopes).
The fused stack is the stacks' mean, and each stack counts by how sharp its
stars are and how little noise it has. The picture has one input for the
channel.

Studio places every channel on the same pixels, including a channel with one
stack. When you add a stack to a channel an open picture already has, the
picture stays on the pixels it had, so its crop and its masks stay in place.
A channel whose stars are in a file of their own, or that has a comet stack,
keeps its stack as it is unless it has several stacks to fuse.

**Stack files** in Picture setup lists every file. Under the list it shows each
file's share of the fused stack and the pixels the stack is on. It also notes a
stack whose stars are too small for its pixels, and one whose stars do not line
up with the others'.

Studio keeps the fused stack with the picture and fuses again only when one
of the files changes.

The stacks of a channel do not all have to overlap each other, but a chain of
overlapping stacks must connect them.

The picture is not opened when a stack Studio has to fuse cannot be plate
solved, has too few stars to measure, or shows no sky the picture covers. When
a channel's only stack cannot be plate solved, Studio registers it on its
stars instead.
Studio shows the reason. To open the picture without fusing, leave one stack
of the channel on the list.

A channel with several stacks takes no **Stars only** file and no **A comet
stack**: each of those belongs to one stack's pixels.

## Add stack files to an open picture

You can add stack files to a picture you opened from files or stacked from
light frames, and choose afterwards what each file holds.

1. At the foot of **Inputs** in the tree, click **Add input from a
   file…** and choose one or more FITS or XISF stack files.
2. When you add one file that needs no choice, Studio adds it at once and
   prepares the picture again. That is:
   - a stack of a channel the picture does not have, which becomes a new
     input;
   - a file whose name has `stars` in it, which becomes the stars of its
     channel's input;
   - a stack whose headers record its comet, which becomes its channel's
     comet stack.
3. Any other file goes on the **Stack files** list in **Picture setup**, and
   Picture setup opens. This covers several files at once, a file whose channel
   Studio cannot read, and a second file of a channel the picture already
   has. Studio fuses a second stack of a channel with the stack the picture
   has: see
   [Fuse several stacks of one channel](#fuse-several-stacks-of-one-channel).
4. In the file's row, choose its **Channel** if none is selected, and
   choose what it **Holds**: **A stack**, **Stars only** or **A comet
   stack**.
5. Click **Prepare the picture again**. Studio runs the picture's tools on
   the new files and keeps your layers and steps. Nothing changes until
   you click it, and **Discard changes** puts the list back as the picture
   has it.

**Stack files** lists every file of the picture, so you can also change
what a stack already in the picture holds. For example, when you added a
file as the H-alpha stack and it holds only that stack's stars, add the
stack the stars were taken from, set the first file's row to **Stars
only**, and click **Prepare the picture again**.

**Prepare the picture again** is disabled while the list cannot make a
picture, and Studio shows the reason above it, as on the start page.

Three things stay as they are on this list:

- The channel and the split of a file the picture already has.
- What a file holds, when it already holds stars or a comet stack in the
  picture, or when its name or headers show it.
- The stacks Studio made from the picture's light frames. **Update
  stacks** keeps the files you added beside them.

A file the picture already has cannot be removed here. A picture whose
stacks come from a PSF Guard server has no **Stack files** list: add the
stack to the target's build in PSF Guard instead.

## Leave out a stack's empty edges

Some stacks have edges with no picture in them: around the panels of a
mosaic, in the corners of a rotated field, or along a dithered edge. A
stack PSF Guard or PSF Studio made records that those pixels have no
sample. Many other programs fill them with 0.

PSF Studio leaves a stack's empty edges out when it prepares the picture,
whichever way the stack records them:

- A step that measures the picture does not count them as dark sky. This
  covers the stretches, background extraction, Linear fit and Weighted
  sum.
- The tools do not change them. A tool that needs a value at every pixel
  is given the stack's sky level there, and the edge is empty again in the
  tool's result.
- The automatic crop removes them. A new picture starts as the largest
  rectangle that every stack covers.

PSF Studio finds zero-filled edges by itself. Pixels at exactly 0 count as
an empty edge when they form a solid area that reaches the border of the
stack. Sky that another program clipped to 0 is scattered among brighter
pixels, so it stays in the picture. Zeros inside the picture stay too.

### A color's stacks are drawn together

The stacks of a picture rarely reach exactly the same pixels. Red, green
and blue make one color, and the narrowband lines Ha, OIII and SII make
another. Where one of a color's stacks has no sample, PSF Studio draws
none of that color's layers. A color drawn from only some of its stacks
would be wrong: an SHO picture is teal where it has no SII.

- Inside the automatic crop nothing changes: every stack has a sample at
  every pixel there.
- Outside it, such a pixel is black. You see this when you set the crop to
  **Trimmed** or **Whole**.
- Only the stacks that visible layers show count. When you hide every
  layer of SII, Ha and OIII are drawn wherever both have a sample.
- A stack alone in its color does not narrow another color. When you add
  Ha to a red, green and blue picture, the color picture stays whole, and
  Ha adds light where it has a sample.
- A layer blended as **Luminance** is drawn together with the colors
  beneath it: where the luminance or a color's stack has no sample,
  neither is drawn.
- Every other layer is drawn wherever its own input has a sample. Stars,
  or an image added from a file, leave the rest of the picture as it is
  where they end.

The canvas and an export follow the same rule. An input viewed alone is
drawn wherever it has a sample.

### Check what PSF Studio found

1. In the tree, open the input and select **Stack**, its bottom row.
2. Read the line under **Empty edges**. It shows the share of the stack
   that is empty edge, or that the stack has none.

When PSF Studio prepares the picture, the run's report also lists each
stack whose zeros it left out.

### Keep a stack's zeros

Choose **Kept** only when a stack has real pixels at 0 along its edge and
PSF Studio left them out.

1. Select the input's **Stack** row.
2. Under **Empty edges**, choose **Kept**. PSF Studio then reads the stack
   as it is.
3. Run the tools, or wait for them if automatic runs are on. The change
   takes effect when the picture is prepared again.

Choose **Left out** to go back. Each stack has its own setting.

### What is not found

- An edge filled with a value other than 0, such as a pedestal or the
  noise another program's gradient removal leaves there. Crop the picture
  instead: see [Crop and rotate a picture](#crop-and-rotate-a-picture).
- A solid area of zeros that does not reach the border of the stack.

### Pictures prepared by an earlier version

A picture prepared before this version read zero-filled edges as dark
sky. When you open such a picture, PSF Studio looks at its stacks:

- When a stack has an empty edge of zeros, PSF Studio marks the picture's
  inputs as needing a run. Run the tools, or wait for them if automatic
  runs are on, and the picture is prepared again with the edges left out.
  Its stretches and its automatic crop can change, because they no longer
  count the edges as sky.
- When no stack has one, the picture stays as it is. Its **Stack** rows
  show **Not looked for yet** under **Empty edges** until its tools next
  run.

## Stack light frames into a picture

PSF Studio can stack a target's light frames itself. You need no master
stacks and no PSF Guard server. Studio matches calibration frames and
stacks with the code PSF Guard uses, so a stack made here is built the way
PSF Guard builds one.

Before you start, put the target's light frames and their calibration
frames in folders on this computer. Calibration frames are bias frames,
darks, dark flats and flats, or masters of them. Every frame is a FITS or
an XISF file. Calibration frames are optional: lights with none that match
are stacked without calibration.

1. Click **Open**.
2. Under **New picture from light frames**, click **Add folders…** and
   choose the lights' folder and the calibration frames' folder. Studio
   also reads the folders inside the folders you choose. **Add frame
   files…** adds single frames. Each time you add or remove a folder,
   Studio reads the frames' headers again.
3. Check the list of folders. Under each folder, Studio shows how many
   light frames and calibration frames it found there. Click the trash can
   to take a folder off the list. Its files are not deleted.
   If a session was recorded under the wrong filter, [correct the filter](#correct-a-filter-before-stacking)
   before you check calibration.
4. When the frames are of more than one target, choose what the picture
   is of beside **Picture of**:
   - **One target**: click the target to stack beside **Target**. The
     target with the most frames is selected first.
   - **Mosaic**: click each panel beside **Panels**; see
     [Stack a mosaic](#stack-a-mosaic).
5. Check the table of the target's filters:
   - **Lights** and **Exposure** are the filter's frame count and total
     exposure time.
   - **Bias**, **Darks** and **Flats** show how many of the filter's lights
     have calibration frames that match them: **All**, **None**, or a
     count such as **30 of 45**. Add the folder with the missing
     calibration frames to raise a count.
   - **Stacked**, at the end of a row, shows that the picture gets a stack
     of that filter. Click it to leave the filter out, and click **Left
     out** to stack the filter again.
6. Choose the **Calibration**:
   - **Automatic** applies every master Studio can build from the matching
     frames. A flat with no bias or dark master is applied only when Studio
     can measure the lights' pedestal to subtract first; without one, the
     flat would brighten the vignetted edges, so Studio leaves it out.
   - **Every master** also applies a flat that **Automatic** leaves out.
     A filter whose calibration cannot be built is not stacked.
   - **Off** stacks the lights as they are.
7. Choose how the lights are stacked: the **Method**, a **Drizzle** and
   **Frame selection**. The defaults suit most nights; see
   [Choose how a picture is stacked](#choose-how-a-picture-is-stacked).
8. Click **Stack and open**. The line beside the button shows how many
   frames and filters the run stacks.

The same folders, target and filters are the same picture. When you have
stacked them before, the line beside **Stack and open** tells you so, and
the run updates that picture's stacks and keeps its edits. Leaving a
filter out makes another picture.

While the run works, a page named for the target, such as **Stacking
M42**, takes the place of the start page. It shows the run's three steps:

1. **Read the frames**: Studio reads the frame headers and sorts the
   calibration frames. When this step ends, it shows how many light frames
   of how many filters the run stacks.
2. **Stack each filter**: a table with a row for each filter, its lights
   and its exposure time. **Progress** shows **Waiting** until the run
   starts on the filter, then what the run is doing: it chooses a
   reference frame, matches the calibration frames, builds the masters and
   stacks the frames. When the filter's stack ends, **Progress** shows how
   many frames are in the stack, or why the filter was not stacked.
3. **Prepare the picture**: Studio aligns the stacks with one another and
   prepares them for the canvas. The picture opens when this step ends.

The top bar shows the same progress in one line, with the time since the
run started. Click **Stop**, on the page or in the top bar, to stop the
run. The start page shows your choices again. The stacks that were
finished stay, so the next run does not build them again.

When a run does not finish, the page stays and shows the reason under
**The picture was not made**. Click **Back to the choices** to change the
folders or the filters, or **Stack again** to run the same choices again.

When you update the stacks of an open picture, **Picture setup** shows the same
table under **The run under way**; see
[Add new frames to a picture's stacks](#add-new-frames-to-a-pictures-stacks).

How Studio sorts the frames:

- Studio reads `IMAGETYP` to tell a light from a bias frame, a dark, a dark
  flat or a flat. A frame with no `IMAGETYP` is a light.
- `OBJECT` is a light's target. A picture is made from one target, or
  from several targets that are the panels of one mosaic.
- `FILTER` is a light's filter. Studio makes one stack for each filter.
  Lights with no `FILTER` are stacked together as luminance. A color
  camera's lights make one color stack, which opens as
  [Open a color camera's stack](#open-a-color-cameras-stack) describes.

How Studio builds the stacks:

- Each light is calibrated with the calibration frames that match its
  camera settings, exposure time and filter, chosen the way PSF Guard's
  [calibration library](../docs/CALIBRATION_LIBRARY.md) chooses them. Lights
  from several nights can each use their own night's flats.
- Studio chooses a reference frame, registers the other frames to it,
  and integrates them with transient rejection. The reference frame comes
  from the frames with the most stars: a light taken through cloud or
  behind an obstruction is not chosen while a light with stars is there.
  A light with no stars cannot be registered, and the stack leaves it
  out.
- Seiza can align a frame only when it is turned less than 10° from the
  reference frame, or half a turn from it after a meridian flip. When the
  lights' headers record rotator angles (`ROTATANG` or `ROTATOR`) more than
  10° apart, Studio takes the reference frame from the angle most frames
  share. The stack leaves out the frames taken at the other angles, and
  Picture setup shows how many.
- The stacks open as a picture the same way stack files do.

Studio leaves out:

- frames in a folder whose name contains `reject`, such as `LIGHT_REJECT`.
  To stack them too, add that folder as well;
- files that are already stacks, when the folders also have light frames.
  Open those with **Add stack files…**. Folders with stacked images and no
  light frames are stacked: see
  [Stack a mosaic from stacked panels](#stack-a-mosaic-from-stacked-panels);
- files whose header cannot be read.

Studio does not grade frames. To leave a frame out of a stack, move the
file out of the folders, or into a folder named for rejects, and update
the stacks.

Studio reads the frames where they are and never changes them. The
masters, the stacks and an index of the frames are kept beside the picture
in Studio's pictures folder, in a folder named `NAME.stacking`.

### Correct a filter before stacking

Suppose the camera used Hα for one night but recorded `L` on every light.
Add that night's folder separately under **New picture from light frames**.
If a parent folder includes those files too, add the night's folder first.
Studio counts a file only under the first input that includes it.

1. Click **Correct filters**. Find that folder and check the number of FITS
   lights beside **L**. The correction applies to every FITS light with that
   label in the folder and its subfolders, including lights you add later.
2. Choose **Ha**. Check **Lights**, **Darks** and **Flats** again. Studio
   groups the lights with the other Ha exposures and matches Ha flats.
   It still checks the camera, temperature and other calibration settings.
3. To undo the correction before stacking, choose **L** again.

Studio saves the rule with the picture. It uses disk space for a working
copy of each corrected light in `NAME.stacking/.corrected-lights`. The
original files, XISF lights, calibration frames and PSF Guard catalog
stay unchanged. If the same folder contains genuine L lights too, use
**Add frame files…** to select the mislabeled files first.

### Stack a mosaic

A mosaic combines overlapping pointings on one canvas. The panels can
form an L or another connected shape. You can use the names in the
`OBJECT` headers or have Studio find panels from the stars in each light.

1. Add the folders with every panel's lights, and the calibration frames,
   as [Stack light frames into a picture](#stack-light-frames-into-a-picture)
   describes.
2. Under **Group lights by**, choose **Header name** if each panel has a
   distinct, reliable name. If names are missing, repeated or incorrect,
   install the star catalog and blind index in **Setup**, then choose
   **Solved position**. Studio checks each light against the star catalog.
   Large sets can take time. Studio leaves out lights it cannot solve and
   shows the count and an example file.
3. Beside **Picture of**, click **Mosaic**. Studio selects the targets
   with `panel` in their names, or every target when none has.
4. Beside **Panels**, click a target to add it to the mosaic or to take it
   out. A mosaic needs at least two panels.
5. Check the filter table and any gaps in the calibration matches listed
   by panel. A match means Studio found candidates. Building a master
   can still fail.
6. Click **Stack and open**. Find a merged FITS file for each successful
   filter in `NAME.stacking/stacks`. Check that the file has a valid WCS
   before using it as a sky overlay. If you replace the file in another
   editor, preserve its WCS or solve the new image again.

**Solved position** compares the sky center of each light with the first
light of each panel. Centers less than a quarter of the smaller field's
short side apart count as the same pointing. This tolerates small offsets
and dithers. Use **Header name** if two intentionally close panels merge.
Solving identifies pointings. The panels still need enough stars in common
to align. Studio reuses solved positions for unchanged lights and keeps
the panel selection when you update stacks. Start a new mosaic to include
a new pointing outside the selected panels.

Studio stacks each filter's lights of every panel onto one canvas, the way
PSF Guard stacks a mosaic project. Each panel's frames are registered to
the panel's best frame, and the panels are joined where their stars
overlap, so neighboring panels must overlap. The picture is named for what
the panels' names share: `M31 Panel 1` and `M31 Panel 2` make `M31`.

Studio lays the canvas out around one panel: that panel keeps its shape,
and the panels farthest from it are stretched most. For a mosaic of three
or more panels, Studio chooses the panel nearest the middle of them, from
the solved positions or the header coordinates. When several panels
are equally near the middle, it takes the first of them by name. Picture
setup shows the choice under the folders, such as **The canvas is laid out
around M31 Panel 5.** Studio uses the first panel by name when the mosaic
has two panels or when a panel's lights have no `RA` and `DEC` headers.

Studio keeps the anchor panel when you update the picture. If a filter
has no frames from that panel, Studio uses the first available panel for
that filter. Check the crop and masks after a change in coverage.

For a mosaic from one telescope, at least two panels must contribute
aligned frames to a filter. The run lists any panels left out of a partial
mosaic. For example, three panels with Hα can form an L even if the fourth
has only OIII. If only one panel has OIII, stack that target separately.
For lights from more than one telescope, see
[Mosaics from several telescopes](#mosaics-from-several-telescopes).

A mosaic's stack is built again
from every frame when its frames change, because the canvas is planned
from all of them.

### Keep three rigs separate on an irregular field

For a field such as LDN 1163, start a separate picture for each rig.
For example, put the 1300 mm mono lights in one picture, the 500 mm
color lights in another and the 243 mm wide-field lights in a third.
Studio can fuse several telescopes in one picture, so separate the
inputs if you want independent results.

- Add the selected lights and calibration files directly. You can skip
  catalog import. Studio reads the files you add, builds its own masters
  and cannot see grades in a separate PSF Guard catalog. Use a folder of
  accepted lights if the original folder still includes rejected frames.
- In the wide-field picture, [correct the filter](#correct-a-filter-before-stacking)
  for any Hα lights recorded as L. The 60, 300 and 600 second Hα lights
  can contribute to the same stack. Studio checks each light against the
  calibration library. Correcting a filter can restore a flat match but
  cannot make a cold dark match a warm light. Review gaps before stacking.
- Choose **Solved position** when two nights share a panel name but cover
  different sky. Check **Panels** before stacking. A solved pointing can
  still be disconnected. If an update finds no lights at all for a
  previously stacked panel, the missing panel stays in the coverage
  report. At least two panels must still join for a single-rig mosaic.

Studio uses Seiza's expanding reference, as in `seiza stack --reference expand`.
The minimum overlap is 5%. Stars must also match across the overlap.
Use demosaiced color for a mosaic. Bayer drizzle is unavailable.

For a mono canvas two to three times the area of a 9576 × 6388 frame,
allow about 11–16.4 GiB for the canvas alone. Studio budgets 96 bytes per
output sample. By default it uses 75% of available memory, less space
for the calibration masters and twice the largest session's masters.
Check available RAM before starting a large mosaic.

For a Stellarium overlay, check the WCS on the final merged FITS file.
If another editor crops or resamples the image, use the updated WCS or
solve that output again. Copying the old coordinates can misplace it.

### Stack a mosaic from stacked panels

When each panel of a mosaic is already a stacked image, made in Studio or
in another program, Studio can join the stacked panels into one picture.

1. Put the panels' stacked images in folders that hold no light frames,
   and add those folders as
   [Stack light frames into a picture](#stack-light-frames-into-a-picture)
   describes. A note under the table of filters shows that Studio found
   stacked images and no light frames.
2. Beside **Picture of**, click **Mosaic**, and check the panels.
3. Click **Stack and open**.

Studio stacks stacked images as they are. It applies no calibration frames
to them, because a stacked image is calibrated already, and frame
selection does not judge them. Each stack's row in Picture setup has a
note that says so.

A program that stacks a mosaic's panels often writes the same `OBJECT`
header into every panel's stack. Studio then tells the panels apart by
where their headers record they point. Stacked images of one target that
point more than a quarter of a field apart are different panels, and
Studio names them after the target, such as `M31 panel 1` and `M31 panel
2`, in the order of their files. The same panel in another filter gets the
same name. For this, each stacked image's header needs its pointing (`RA`
and `DEC`) and its pixel scale (the focal length and the pixel size).
Without them, the stacked images of one `OBJECT` stay one target: give
each panel's stack its own `OBJECT` header instead.

Stacked images of one target that point at the same field are stacked
together as that target's lights. When they are from different
telescopes, Studio fuses them, as
[Stack lights from several telescopes](#stack-lights-from-several-telescopes)
describes. Two telescopes rarely frame a target the same way, so Studio
names panels only when two stacked images with the same pixel scale point
apart. Stacked images of one target with different pixel scales stay one
target however far apart they point.

Folders that have light frames as well as stacked images are stacked from
the light frames, as before. Studio leaves the stacked images out, and a
note under the table of filters shows how many.

### Stack lights from several telescopes

You can stack one target's lights from two or more telescopes or cameras
into one picture. The star catalog must be installed: see
[Install catalogs and models](#install-catalogs-and-models).

1. Add the folders with every telescope's lights, and each telescope's
   calibration frames, as
   [Stack light frames into a picture](#stack-light-frames-into-a-picture)
   describes.
2. Check the note under the table of filters. It lists the telescopes
   Studio found, and shows whether the star catalog is
   installed.
3. Under **Sky in the picture**, choose what the picture covers. See
   [Choose the sky in the picture](#choose-the-sky-in-the-picture).
4. Click **Stack and open**.

Studio sorts each filter's lights by the telescope and camera their headers
record: `TELESCOP`, `INSTRUME`, the focal length, the frame size and the
binning. A light whose header leaves out the telescope, the camera or the
focal length goes with the lights the rest of its header matches. Focal
lengths within 5% of each other are one telescope's.

For a filter with lights from more than one telescope, Studio stacks each
telescope's lights on their own, with that telescope's calibration frames.
It then plate solves each stack and fuses the stacks into the filter's
stack with Seiza. The fused stack is the stacks' mean, and each stack
counts by how sharp its stars are and how little noise it has. A sharp
stack counts for more than its frame count alone would give it, and a
noisy or soft stack counts for less. Where one telescope's frame ends, or
its stars are clipped, the fused stack is made of the other telescopes'
stacks, and changes smoothly across the edge.

Studio places every filter on the same pixels. A filter with lights from only
one telescope is placed there too, so you can combine H-alpha from one
telescope with OIII from another, even when their pixel scales differ. A
picture you already stacked stays on the pixels it was on, so its crop
and its masks stay in place. The fused stack is no sharper than its
sharpest stack: fusing does not deconvolve.

The run's page shows which telescope's lights are being stacked. Picture setup
shows, under the filter's row, each telescope's share of the fused stack and
the pixels the stack is on. The fused file's FITS header lists each telescope's
name, camera, frames and share. Picture setup also notes a telescope whose
stars are too small for its pixels, and one whose stars do not line up with the
others'.

A filter is not stacked when one of its stacks cannot be plate solved, has too
few stars to measure, or shows no sky the picture covers. The run's page shows
the reason. A filter with lights from only one telescope is still stacked when
it cannot be plate solved, and Studio registers it on its stars instead. To
stack every telescope's lights as one stack, choose **Stack together** under
**Lights from several telescopes**. Lights whose frames are another size than
the reference frame's are then left out.

#### Mosaics from several telescopes

Choose the panels as [Stack a mosaic](#stack-a-mosaic) describes. The
telescopes can each shoot every panel, divide the panels between them, or add
a close-up to a wide mosaic: choose the close-up's target as a panel too.

For each filter, Studio stacks each telescope's panels into a mosaic of its
own and fuses the mosaics. When some of a telescope's panels do not touch the
others, as when another telescope shot the panel between them, each group of
panels that touch is one stack. Studio finds the groups from the lights' `RA`
and `DEC` headers and pixel scale. When these do not settle whether two
panels overlap, it plate solves a light of each.

- The picture always covers every panel, whichever choice **Sky in the
  picture** shows.
- A stack counts for more in the panels where it has more frames, so a panel
  with few frames from a telescope adds little noise.
- A filter does not need lights of every panel. Picture setup notes the panels
  that a filter has no lights of; that sky is empty in the filter's stack
  unless another panel covers it.
- Every group of panels must overlap another telescope's, directly or through
  other groups. Otherwise the stacks cannot be put on one level, and the
  filter is not stacked.
- A mosaic you already stacked with all of its telescopes together stays on
  its frame when you update it, so its crop and masks stay in place. To keep
  one stack for all of its lights, choose **Stack together** under **Lights
  from several telescopes**.

#### Choose the sky in the picture

**Sky in the picture** chooses how much of the sky a picture from several
telescopes covers:

- **One telescope's frame** covers the frame of the telescope with the finest
  pixels. Sky that only the others show is left out. This is the default.
- **All the sky covered** covers every telescope's frame. Its pixels are those
  of the finest telescope that shows at least a quarter of that sky, so a small
  close-up does not make the whole picture larger. When memory is short, the
  pixels are coarser. Studio shows the scale under the filter's row or the list
  of files.

A color picture needs all of its filters, so the automatic crop still cuts a
picture to the sky that every filter covers. **All the sky covered** shows more
when each filter has stacks that cover the outer sky. To see sky that only some
filters cover, select the final picture and set its crop to **Whole**. A layer
of one filter shows all the sky that filter covers. A color layer is black where
one of its filters has no data.

The picture keeps its frame when you add lights or files later. When part of a
new telescope's sky is outside **All the sky covered**, Studio notes it. To lay
the picture out again, switch to **One telescope's frame**, update the picture,
and switch back.

Studio shows the choice for stack files when a channel has more than one
stack, or when the files are from different telescopes or cameras, such as an
H-alpha file from one telescope and an OIII file from another. To tell them
apart, Studio compares the pixel scales in the files' headers or, when a header
has none, the cameras or the frame sizes. Lining up stacks with different pixel
scales needs the star catalog.

For a picture made from light frames, change the choice under **Stacking** in
Picture setup and click **Update stacks**. For a picture made from stack files,
change it under **Stack files** and click **Prepare the picture again**. This
changes the picture's frame, so its crop and masks are no longer in the right
places.

### Add new frames to a picture's stacks

A picture stacked from light frames remembers its folders and how its
last run went. After a new night:

1. Copy the new frames into the folders the picture reads.
2. Open the picture and click **Picture setup**. Under **Light frames**, Picture setup
   lists the folders and looks at them for changes. A line under the
   folders shows the result:
   - the folders have the frame files the last run read, so the stacks
     are up to date;
   - the folders have more or fewer frame files than the last run read,
     or files in them changed. **Update stacks** is then highlighted;
   - a folder is not on this computer. Studio stacks nothing until every
     folder is there: connect the disk it is on, or
     [change the folders](#change-the-folders-a-picture-is-stacked-from).
3. Click **Update stacks**.

Picture setup looks at the folders when you open it, after each run, and when you
click **Check the folders again**. It compares the files' names, sizes and
times with those the last run read, and reads no frame.

Studio reads the folders again and builds only what changed:

- New lights captured after the frames already in a stack are added to
  that stack when they use the masters the stack already uses. The earlier
  frames are not stacked again.
- A stack is built again from every frame when frames were removed or
  changed, when a new light was captured before frames already in the
  stack, or when the masters its lights use changed. A new night with its
  own flats adds a set of masters, so its filter's stack is built again.
- A stack with nothing new is left as it is.
- A stack keeps its reference frame while that frame is still in the
  folders, so new frames are aligned with the frames already stacked.

Studio then prepares the picture again. Your layers, steps and masks are
kept.

To build every stack from every frame, click **Stack everything again**.
Studio keeps the masters whose calibration frames did not change.

### Choose how a picture is stacked

The start page and Picture setup show the same stacking choices. On the start
page they apply to the new picture. In Picture setup they apply to the open
picture at its next **Update stacks**, which builds again each stack the
change affects.

The method's choices are the ones PSF Guard offers under **Settings →
Processing → Stacking → Stacking method**, with the same labels, help and
defaults; see [Stacking method](../docs/STACKING_PREVIEWS.md#stacking-method).
Under each row, Studio shows what the current choice does. Rest the
pointer on a row's label to read what the choice is for.

**Method details** and **Selection limits** are collapsed while a preset
or a selection level holds. A line under each shows its current choices.
Click the section's name to open it, and again to collapse it. When
the choices are custom, the section is open. Studio keeps each section as
you last left it, on the start page and in Picture setup.

- **Method** sets every choice below to a preset:
  - **Recommended**, Seiza's defaults, with a final pass that removes
    satellite trails from every frame.
  - **Draft**, the same without the final pass. It is faster, but a trail
    in one of the first few frames can remain.
  - **Classic**, the method PSF Guard used before these choices existed.

  A preset keeps your **Drizzle** and **Color cameras** choices, except
  that **Draft** turns the drizzle off. Change any single choice after a
  preset, and **Method** shows that none is selected.
- **Final pass**, **Normalization**, **Frame weights**, **Orientation group
  margin**, **Registration** and **Resampling**, under **Method details**,
  are PSF Guard's choices.
  Studio has no quality grades, so it always chooses the reference frame
  by Seiza's score of each light's stars.
- **Drizzle** places each light's pixels on a grid 1 to 4 times finer
  than the reference frame's, instead of resampling them. It helps when
  the lights are dithered by several pixels and the stars are only a few
  pixels across. **Drop size**, shown while a drizzle is on, sets each
  pixel's footprint: smaller drops are sharper but leave more noise. A
  drizzle follows the final pass, so choosing a scale sets **Final pass**
  to **Reintegrate**. Drizzle needs at least three accepted lights and skips north-up
  stacks. It works on mosaics and preserves the blended seams. For
  color-camera mosaics, choose **Demosaic**. **Bayer drizzle** skips the
  final pass on Bayer data and cannot be used for a mosaic.
- **Color cameras** chooses **Demosaic** or **Bayer drizzle** for one-shot
  color lights.
- **Frame selection** leaves out poor lights before stacking. Studio
  measures each light's stars and compares it with the median light of the
  same filter, or of the same panel in a mosaic. **Lenient**, **Standard**
  and **Strict** leave out more lights in turn. While selection is on, you
  can set each limit under **Selection limits**:
  - **Fewest stars** leaves out a light with fewer stars than that share
    of the median light's: cloud over part of the frame.
  - **Star signal** leaves out a light whose stars stand out less from
    the sky than that share of the median light's: haze, cloud, or poor
    focus.
  - **Elongation** and **Star size** leave out a light whose stars are
    that many robust spreads more elongated or larger than the median
    light's: wind, a guiding error, lost focus or poor seeing.

  A filter with fewer than 3 measured lights keeps all of them. Picture setup
  lists each light left out with the measurement that failed.
- **Lights from several telescopes** chooses what Studio does with a
  filter's lights from more than one telescope or camera. **Fuse** stacks
  each telescope's lights on their own and fuses the stacks. **Stack
  together** makes one stack of all of them. See
  [Stack lights from several telescopes](#stack-lights-from-several-telescopes).
- **Sky in the picture** chooses whether a picture from several telescopes
  covers one telescope's frame or every telescope's. See
  [Choose the sky in the picture](#choose-the-sky-in-the-picture).

### Read how the stacks were built

Picture setup keeps the record of the picture's last run, and shows it each time
you open the picture:

- a table with a row for each filter's stack: the frames stacked, the
  exposure time, the kinds of calibration master applied, and the number
  of frames left out;
- under a row, the reasons frames were left out, calibration warnings and
  notes about the last build;
- under the table, which stacks the last run built and how long ago it
  ran;
- the filters you left out and a calibration other than **Automatic**,
  under the folders;
- the stacking choices, under **Stacking**;
- a run that did not finish, with the reason. The table then still shows
  the run before it.

### Change the folders a picture is stacked from

Use this when you moved the frames, when a new night is in another folder,
or after you imported the picture's workspace on another computer.

1. Open the picture and click **Picture setup**.
2. Under **Light frames**, click **Add folders…** or **Add frame files…**
   to add an input. Click the trash can beside a folder to take it off the
   list. A picture keeps at least one folder, so add the new folder before
   you remove the last old one.
3. Click **Update stacks**. Nothing is stacked until you do.

Studio changes no file in a folder you remove. The lights that were in it
leave the stacks at the next update.

Adding the same folders on the start page, with the same target and
filters as when you first stacked the picture, opens the same picture and
updates its stacks in the same way.

## Open a color camera's stack

Click **Open**, then **Add stack files…**, and add the stack file of a
one-shot-color camera: a FITS or XISF file with three planes. PSF Studio
splits it into channel stacks and opens them as the picture's inputs.
**Split into**, in the file's row, shows the mode Studio chose:

- **Red, green and blue**, when the stack's `FILTER` header is a broadband
  filter's or it has none. The recipes are **RGB** and **RGB with RGB
  stars**. Colors are calibrated against Gaia when the star catalog is
  installed and the stack can be plate solved.
- **H-alpha and OIII**, when the `FILTER` header is a dual-band filter's,
  such as `L-eXtreme`, `L-eNhance`, `L-Ultimate`, `ALP-T` or `NBZ`. A file
  with no `FILTER` header is judged by its name. The recipe is
  **Narrowband**, with the HOO and Foraxx-HOO palettes. PSF Studio
  separates the two lines by how a Sony IMX571 color sensor records each.
- **SII and OIII**, when the name is a filter's that passes those two
  lines, such as `C2` or `SII-OIII`.

To choose another mode before the picture opens, click it beside **Split
into**. To choose another mode for an open picture, open **Picture setup**.
**One-shot-color stacks** lists the
stack with its filter and three modes. Click a mode. PSF Studio opens the
same files as another picture with that mode's inputs, and keeps the
picture you were in as it was.

Open a broadband stack and a dual-band stack of one target together to get
red, green, blue, H-alpha and OIII in one picture, for **Narrowband with
RGB stars**. The stacks are registered to the first file.

A picture opened from a PSF Guard server has no mode control in Picture setup: the
server splits the stack. Choose the mode with **Split into** on the stack's
card in PSF Guard.
[One-shot-color processing](../docs/design/osc-processing.md) explains the
split and what its defaults assume.

## Use stars removed in another program

When you removed a stack's stars in another program, such as StarXTerminator
or StarNet in PixInsight, open the starless stack together with its stars.
PSF Studio lists the stars under **Stars and lines**, as it lists the stars
its own star removal keeps, and draws them on a layer of their own over the
picture. Star stretch, Star reduction and the tools work on them.

1. Save the stars as a FITS or XISF file, with `stars` as a separate word in
   its name, such as `M42_Ha_stars.fits`. PSF Studio reads its channel from
   its `FILTER` header or its name, as it reads a stack's.
2. Name the starless stack with `starless`, such as `M42_Ha_starless.fits`.
3. Click **Open**, then **Add stack files…**, and add the starless stack,
   its stars and the other channels' stacks. The stars' row shows **Stars
   only** beside **Holds**. For a stars file whose name does not contain
   `stars`, click **Stars only** in its row.

The stars must fit the starless stack:

- They are the size of the stack, and PSF Studio refuses them otherwise.
- They come from the same run as the starless stack and keep its scale.
  StarXTerminator's command-line program rescales what it writes to 0–1,
  so its stars fit its starless output, not the stack you gave it.
- Each channel has at most one stars file.

Registration matches stars, so PSF Studio registers a starless stack with
its stars added back, and registers the other stacks to a stack that has
no stars file. A starless stack opened without its stars, next to other
stacks, cannot be registered; PSF Studio reports the error and does not
open the picture.

To add stars to a picture that is already open, click **Add input from a
file…** at the foot of **Inputs** and choose the file. A file whose name
contains `stars` is added as the stars of its channel's input at once. For
any other stars file, set its row to **Stars only** under **Stack files**
in Picture setup; see
[Add stack files to an open picture](#add-stack-files-to-an-open-picture).
The picture needs an input of the stars' channel and no stars for it yet.

## Subtract continuum from a line

Continuum subtraction removes the broadband light under Ha, OIII and SII,
fitted from the R, G and B stacks, so the line shows only its emission.

1. Select an Ha, OIII or SII input in the tree.
2. Under **Continuum**, click **Subtract**. The setting applies to every
   line in the picture.
3. Under **Method**, choose how the continuum is fitted:
   - **Stars**, for nebulae and star fields. New subtractions start with
     it.
   - **Galaxy**, for galaxies.
   - **One scale**, which gives each line one scale whatever the color.
     Pictures made before **Method** was added use it.
4. Click **Run tools**. PSF Studio adds each line without its continuum
   as an input, such as **Ha line**.

### Fit the color of the stars

A red star gives a line another share of its broadband light than a blue
star does, so one scale leaves light at some stars and dark spots at others.
**Stars** measures field stars of every color and fits a weight for each of
two stacks: R and G under Ha and SII, G and B under OIII. A weight may be
negative. Without a G stack, Ha and SII use one scale from R.

**Strength %** changes how much of the continuum is subtracted. Lower it if
stars or dust turn dark, and raise it if stars stay bright.

### Fit the color of a galaxy

The old stars in a galaxy's core and the young stars in its arms need
different scales. **Galaxy** finds the galaxy, splits it by color into a
red, a middle and a blue third, and fits each to its own color. Regions
brighter in the line than their color explains are left out of the fit, so
the H II regions stay. Around the galaxy, the field stars' weights are used.

It needs the R, G and B stacks. Remove background gradients from the line
and from R, G and B first: a gradient changes the color of faint arms.

- **Strength %** changes how much is subtracted in the whole picture.
- **Core strength %** also scales the red third. Lower it if the core turns
  dark.
- **Color cutoff** is how many times the sky's noise the galaxy must reach
  in R, G and B before its color is used. Lower it to follow fainter arms.
  Raise it if the edge of the galaxy looks blotchy.

The run's report lists the weights, how many stars were used and how much
of their light is left. For a galaxy it also lists how the scale changes
with color in each third. If the galaxy is too faint to fit, the report
explains why and the line is not added.

The galaxy fit follows the published method of Ogle et al. 2026
([doi:10.3847/1538-4357/ae733a](https://doi.org/10.3847/1538-4357/ae733a)).
Splitting the galaxy into thirds follows Photometric & Color Continuum
Subtraction by Tim Schaeffer of the Deep Sky Collective.

### Saturated stars

The fit leaves out stars whose cores saturated. PSF Studio finds them in
one of two ways:

- A stack from PSF Guard has a clipping map that marks each pixel that
  saturated. **Saturation level** shows **From the stack's clipping map**.
- For a stack without a clipping map, such as one opened from a file,
  each run measures which stars saturated from the stack's pixels: stars
  with flat or widened cores, and stars that peak at the brightest level
  in the stack. PSF Studio covers each with a disc and adds the discs to
  **Masks** as a mask such as **Saturated stars of R**.

### Check the saturated stars

1. Under **Masks**, select **Saturated stars of R**, or the mask of another
   stack. **Measured** shows how many stars the last run found.
2. To leave out a star the run missed, choose the mask brush, choose
   **Adds**, and paint over the star.
3. To keep a star in the fit, choose **Removes** and paint over its disc.
4. Click **Run tools**. The next run measures the stars again and keeps
   your strokes.

### Set a saturation level

A saturation level also leaves out stars that peak near it. For a stack
opened from a file, PSF Studio reads the level from its `SATURATE` or
`SATLEVEL` header. When the file has neither, PSF Studio takes the file's
full scale: 65535 for a 16-bit stack and for a WBPP master. A
floating-point stack with no header and no declared range shows **Not
given**.

To set the level yourself, select the input and drag **Saturation level**
to the value of the stack's saturated star cores. Click **Use the file's**
to go back to the file's level, or **Clear** when the file gives none. PSF
Studio applies a new level the next time the tools run.

## Process a comet

A comet picture needs two stacks of each channel from the same frames: one
made on the stars and one made on the comet. PSF Studio places each comet
stack by its channel's stack made on the stars, whose stars it can match.

### Open a comet from PSF Guard

Before you start, build the comet target's stacks in PSF Guard. See
[Comets](../docs/STACKING_PREVIEWS.md#comets).

1. In PSF Studio, click **PSF Guard**, choose the server, the project and
   the comet target, and open it.
2. PSF Studio opens the comet stacks as one more numbered set after the
   star stacks, such as `red.2`, `green.2` and `blue.2`, and places them so
   the comet lines up with the star stacks. The tree shows them as
   **R comet**, **G comet** and **B comet**; the star stacks are **R**,
   **G** and **B**.
3. A new picture starts with the **Comet over its stars** recipe: the
   comet's red, green and blue with their stars removed, under the stars
   of the star stacks. The recipe needs a star removal tool:
   StarXTerminator or the [Seiza star removal model](#remove-stars-with-the-seiza-star-removal-model).

### Open a comet from files

1. Click **Open**, then **Add stack files…**, and add each channel's
   stack made on the stars and its stack made on the comet. PSF Studio
   reads each file's channel from its `FILTER` header or its name.
2. PSF Studio treats a stack as a comet stack when its headers record the
   comet's position, as stacks from PSF Guard and Seiza's `stack --comet` do.
   The file's row shows **A comet stack** beside **Holds**.
3. A stack from another program, such as PixInsight's CometAlignment, has
   no such headers. Click **A comet stack** in its row. To add one to a
   picture that is already open, click **Add input from a file…** at the
   foot of **Inputs**, then set the file's row to **A comet stack** under
   **Stack files** in Picture setup; see
   [Add stack files to an open picture](#add-stack-files-to-an-open-picture).
4. When the comet stacks are ready, open **Picture setup**, click **Comet over
   its stars** under **Recipe**, then click **Use this recipe**. PSF
   Studio replaces the picture's layers with the comet's layers, masks
   the stars around the comet and sets the comet's stretches. Until you
   click **Use this recipe**, the picture keeps the layers it had.

A picture opened with its comet stacks in step 1 starts from **Comet over
its stars**, as one opened from PSF Guard does. For a comet stack without
comet headers, PSF Studio finds the nucleus as the
brightest coma in the stack and moves each channel's comet onto the first
one's, so channels taken at different times show one comet. It does not know
the line the comet drew across the stacks made on the stars, so it masks
the stars only around the nucleus. Each channel takes one stack made on the
stars and one made on the comet.

Choose another recipe in **Picture setup** to process the star stacks alone.

The comet's stretch reaches its brightest head, so the coma keeps its
gradient to the nucleus, and the comet's red, green and blue share one
curve. The comet stacks take the color calibration measured on the star
stacks, so the comet's sky is as neutral as the stars' sky.

### Rename a stack

To give a stack your own name, select its row in the tree, such as
**R comet**, click the name under **Name** in the right pane, type the new
name and press Return. The
tree, the layers that show the stack, and the steps that use it show the
new name. To go back to the default name, click **Use the default name**,
or clear the field and press Return. The default name is the one PSF
Studio gives the stack, such as **Ha 60 s** or **R comet**. Tools, recipes and the MCP server
still refer to the stack by its input name, such as `red.2`.

## Read the tree

The left pane lists everything the picture is made of. Read it from the
bottom up, as you read a layer panel: each row uses the rows below it.
From top to bottom, the tree shows:

1. **Picture.** **Final picture** is the picture with every step.
   **Combined** is every layer blended. A document saved by an older
   version may list Finish steps between them, with the step that runs
   last on top.
2. **Combine.** The layers. The layer drawn last is on top. A layer's own
   edits are listed under the layer, with the edit that runs last on top.
3. **Masks.** The masks that limit the layers. A mask is made from the
   inputs below it.
4. **Stars and lines.** One group for the stars, or for the emission line,
   that a tool took out of an input. They are listed above the inputs
   they come from. This section starts open. Click its heading to fold
   it; PSF Studio keeps it folded until you open it again or close the
   window.
5. **Inputs.** One group for each input.

A new step or layer goes on top of its group, because it runs after the
steps the group already has. PSF Studio selects the new row.

### Rows of an input

Click the mark in front of an input, or select the input, to list its
rows:

- The input's own row shows the input as the layers receive it: after
  every step of the input that is on. Its controls show which layers use
  the input, its tools and whether they need to run, and the steps you can
  add.
- The input's steps follow, with the step that runs last on top.
- **Stack**, the bottom row, shows the channel stack before any step. Its
  controls list what PSF Studio knows about the file: the filter, the size
  in pixels, the frames and exposure when the stack records them, the
  file's path, and for a channel of a one-shot-color stack, the stack file
  and its split mode. A filter's further stack, such as **Ha 60 s**, lists
  its own file's facts. Under **Empty edges** they show how much of the
  stack has no picture in it, and whether PSF Studio leaves those pixels
  out: see [Leave out a stack's empty edges](#leave-out-a-stacks-empty-edges).
  Under **Maps** they show the stack's coverage and rejection maps, when
  the stack has them: see
  [See a stack's coverage and rejection maps](#see-a-stacks-coverage-and-rejection-maps).
  You cannot turn off, move or remove **Stack**.

The bottom row of a group under **Stars and lines** has the name of what
the tool took out, such as **Stars from Ha** or **Line from OIII**.

An input with no steps shows the same picture on its own row and on
**Stack**.

### See a stack's coverage and rejection maps

A stack that PSF Guard or PSF Studio built keeps two maps of itself.
**Coverage** shows how many frames reached each part of the stack: an edge
that only some frames cover is darker, and noisier in the picture.
**Rejected samples** shows how many samples the stack left out at each
part, such as where a satellite trail crossed.

1. In the tree, open the input and select **Stack**, its bottom row.
2. Look under **Maps**. Each map is drawn in gray, and the line under it
   gives its range.

White is the highest value on the coverage map. On the rejection map,
white is the value that 99 of 100 cells stay at or below, so a few cells
with many rejected samples do not leave the rest of the map black. Each map
has at most 128 by 128 cells over the stack, so it shows which part of a
stack is thin, not single pixels.

Where the maps come from:

- A picture opened from a PSF Guard server downloads each stack's maps with
  the stack.
- A stack PSF Studio built from light frames has its maps from that run.
- A channel split from a one-shot-color stack shows the color stack's
  maps: its own color's for red, green and blue, and the mean of the three
  for a line.
- A workspace file carries the maps with the stacks.

**Maps** is not shown for a stack with no maps: a stack file from other
software, a stack built before PSF Guard 0.17, or a stack fused from
several files.

### Picture setup

**Picture setup** stays at the foot of the tree and does not scroll with the rows.
Picture setup does not draw anything, so it is not a row of the picture. Click
**Picture setup** to show the recipe, where each input goes and the picture's
parts over the canvas. Select any row of the tree to show the canvas
again.

To start the picture's layers again from a recipe, see
[Choose a recipe](#choose-a-recipe). To add one thing and keep the rest,
see
[Add one thing to a picture without starting again](#add-one-thing-to-a-picture-without-starting-again).

For a picture stacked from light frames, Picture setup also lists the folders the
picture reads and has **Update stacks**; see
[Add new frames to a picture's stacks](#add-new-frames-to-a-pictures-stacks).

### Choose a recipe

A recipe makes the picture's layers for you: which inputs the picture
shows, the parts they are in, and how the parts combine. PSF Studio lists
only the recipes the picture's inputs can fill.

1. Click **Picture setup** at the foot of the tree. Under **Recipe**, each
   card shows a recipe's name and what the recipe makes. The card of the
   recipe the picture uses is highlighted and shows **In use**.
2. Click anywhere on a card. Under the cards, PSF Studio shows what the
   recipe replaces and what stays. The picture has not changed yet.
3. Click **Use this recipe**. To keep the picture as it is, click
   **Cancel**.

The **Recipe** menu above the layers offers the same recipes. Pick one,
then click **Use this recipe** under the menu.

A recipe replaces the layers that show your inputs, and the parts they are
in. Adjustment layers stay, and so do each input's steps. Some recipes
also change steps or add a mask; the text under the cards lists those
changes before you click **Use this recipe**. See
[Start an LRGB picture with a Masked stretch](#start-an-lrgb-picture-with-a-masked-stretch),
[Use a super luminance in an LRGB picture](#use-a-super-luminance-in-an-lrgb-picture),
[Add sulfur in gold to a narrowband picture](#add-sulfur-in-gold-to-a-narrowband-picture)
and
[Fill a burnt-out center from narrowband](#fill-a-burnt-out-center-from-narrowband).
Undo puts the picture back as it was.

A recipe that puts stars in color over a narrowband nebula starts their
**Star stretch** at an **Amount** of 3. A narrowband field is usually deep
and full of stars, and at 5, where a new Star stretch starts, the stars
cover the nebula. Raise **Amount** for larger and brighter stars. A Star
stretch the picture already has keeps its Amount.

A Studio picture on the web works the same way: click **Recipe**, click a
recipe, then click **Use this recipe**.

### Add one thing to a picture without starting again

A recipe makes the picture's parts again. To add one thing and keep the
rest of the picture, use a recipe under **Add to this picture**. PSF
Studio changes only what that recipe is for. Your other parts, layers,
masks and steps stay.

1. Click **Picture setup** at the foot of the tree. Under **Add to this
   picture**, each card shows what it adds. A card that shows **In the
   picture** is already part of the picture.
2. Click anywhere on a card. Under the cards, PSF Studio lists each
   change it would make to this picture. A change in bold removes or
   replaces something the picture has. The picture has not changed yet.
3. Click **Make these changes**. To keep the picture as it is, click
   **Cancel**.

If you change the picture after step 2, the list can be out of date.
When it is, a click on **Make these changes** changes nothing: PSF
Studio lists the changes again for the picture as it is now, and waits
for another click.

The **Recipe** menu above the layers lists the same choices under **Add
to this picture**. One **Undo** takes all of the changes back.

PSF Studio lists only the choices the picture can take.

| Choice | What it changes |
|---|---|
| **Super luminance** | The part that shows your luminance stack shows the sum of luminance, red, green and blue instead. The part keeps its place, opacity, mask and steps. The new **Super luminance** input starts with the settings of the luminance stack's Stretch step, so the picture keeps its brightness. See [Use a super luminance in an LRGB picture](#use-a-super-luminance-in-an-lrgb-picture). |
| **Luminance** | The luminance part shows your luminance stack by itself again. A sum that no layer and no mask uses is removed with its steps. |
| **Synthetic luminance from RGB** | For a picture with no luminance stack. Adds a part above **Color** that shows red, green and blue added together. See [Make a luminance when you have no luminance stack](#make-a-luminance-when-you-have-no-luminance-stack). |
| **Synthetic luminance** | For a narrowband picture. Adds a part above **Nebula** that shows Ha, OIII and SII added together, at 70% opacity. See [Make a synthetic luminance for a narrowband picture](#make-a-synthetic-luminance-for-a-narrowband-picture). |
| **Hydrogen as luminance** | For a narrowband picture. Adds a part above **Nebula** that shows Ha, at 70% opacity. See [Use hydrogen as luminance in a narrowband picture](#use-hydrogen-as-luminance-in-a-narrowband-picture). |
| **RGB stars** | Puts the stars of red, green and blue on layers of their own over the picture's other parts, with a **Star stretch** step. |
| **Stars from Ha and OIII** | The same with the stars of Ha and OIII in color. See [Color a narrowband picture's stars from Ha and OIII](#color-a-narrowband-pictures-stars-from-ha-and-oiii). |
| **Stars on a layer of their own** | Puts the stars of one input on top in white. |
| **Emission lines** | Adds your narrowband stacks over the color, each in its own color, at 50% opacity. |
| **Masked stretch with a Curves layer** | Replaces the first Stretch step of luminance, red, green and blue with a **Masked** stretch at a **Background** of 0.20, and adds a **Curves** layer on top unless the picture has one. A super luminance's Stretch step changes too. The settings those Stretch steps had are not kept. See [Hold bright stars and cores below white with a Masked stretch](#hold-bright-stars-and-cores-below-white-with-a-masked-stretch). |
| **Second stretch for a bright core** | For a picture with a luminance part. Adds a layer to that part that stretches the luminance a second time, more gently, and a mask that shows the layer only in the bright core. Nothing else changes. See [Give a bright core a second stretch](#give-a-bright-core-a-second-stretch). |
| **Less color fringing on stars** | For a picture with stars in color on layers of their own. Adds a **Color mixer** step to that part, which takes most of the color out of purple and magenta and a little out of blue. Use it when bright stars have purple edges. |

Where a new part goes:

- A luminance part goes above the color or the nebula, and beneath the
  stars. When the picture already has a luminance part, that part stays
  and shows the new input.
- A stars part goes above the picture's other parts. Adjustment layers
  that were on top stay on top.
- **Emission lines** goes beneath the luminance part, or above
  **Color** when the picture has none.

A choice that puts stars on layers of their own replaces the stars the
picture showed before:

- A part that showed only stars is removed with its layers.
- A **Star stretch** step for stars that no layer shows any more is
  removed.
- A **Stars it took out** layer from a Star removal step that runs
  after the stretch is hidden.

PSF Studio then adds a star removal tool to the inputs that have none
and runs it, as it does for a recipe.

A part you renamed keeps its name. A luminance part whose opacity you
changed keeps that opacity.

A Studio picture on the web has the same choices in its **Recipe**
dialog, with two exceptions:

- The three that put stars on layers of their own are left out when
  their stars have not been removed yet, because the web page cannot
  run a star removal tool.
- **Second stretch for a bright core** is left out, because **Match at
  the edge** is in PSF Studio only.

## Extract the background

Select a **Background extraction** step under an input to choose how Studio
finds the sky's background. A change of **Method** or of its settings takes
effect when the tools run. **Amount** sets how much of the correction is
applied, and needs no run.

| Method | What it does | Use it for |
|---|---|---|
| **Surface** | Fits a plane or a gentle curve through quiet patches of sky. | An even gradient across the frame. |
| **Multiscale** | Models the background from the whole frame down to **Scale**, and leaves stars and objects smaller than about half of **Scale** out. | A glow from one corner, or a gradient a curve cannot follow. |
| **GraXpert** | Runs GraXpert's AI background model on each input. | A complex gradient, when you have GraXpert installed. |

Regions you draw with **Draw a region** are kept out of the Surface and
Multiscale fits. They do not apply to GraXpert.

To add a region for each large galaxy, nebula and cluster in the picture,
click **Add catalog objects**. Do this when a nebula or a galaxy fills
much of the frame: without a region, its faint light can be measured as
sky and taken out. Studio may have to plate solve the picture first,
which can take a minute, and it needs the **Object catalog** from
**Settings**.

### Use a reference image

With **Multiscale**, you can give Studio a reference image: another picture
of the same sky that does not have this picture's gradient, such as a wider
field or a survey image. Studio then models what this picture has and the
reference has not. An object of any size stays in the picture, and you can
set **Scale** much smaller.

The reference must:

- show the same sky as the picture, or part of it;
- be linear: as stacked, not stretched;
- have no gradient of its own. A gradient in the reference is added to
  your picture, and Studio cannot check for one.

To use one:

1. Select the **Background extraction** step and choose **Multiscale**.
2. Beside **Reference image**, click **Choose…** and choose a FITS, XISF or
   TIFF file. Studio copies the file into the picture's folder, so the
   picture keeps working when the original moves, and a workspace file
   carries it.
3. Run the tools.

Studio places the reference on the picture by the two images' plate
solutions:

- **The reference's** is the one in its header. When the header has none,
  Studio plate solves the file from its stars as soon as you choose it,
  which can take a minute and needs the star catalog and the blind index
  from **Settings**. Studio keeps that solution with the picture. A file
  that has no plate solution and cannot be solved is not taken as the
  reference, and the status line shows why.
- **The picture's** is the plate solve of its first stack, which Studio
  makes when the tools run if the picture has none yet.

- Red, green and blue are each fitted against the same channel of a color
  reference. Every other input, such as luminance or H-alpha, is fitted
  against the mean of the reference's three channels. A mono reference is
  used for every input.
- The reference's brightness scale and pedestal need not match the
  picture's: Studio finds the factor between them from the stars and
  objects both show.
- Where the reference does not cover the picture, the model continues from
  the sky the reference does cover, so a gradient there is corrected less
  well.

Click **Change…** to choose another file, or **Remove** to fit the picture
alone again. Studio does not fetch survey images: download one yourself and
choose the file.

### Use GraXpert

GraXpert is a separate program. Install [GraXpert](https://www.graxpert.com/),
open it, choose **AI** as the interpolation method and run a background
extraction once, so GraXpert downloads its background model. Studio never
downloads the model, and shows why GraXpert cannot run until the model is
on this computer.

Studio looks for GraXpert in the `PSF_GUARD_GRAXPERT` environment variable,
on your PATH and in GraXpert's own install folder
(`/Applications/GraXpert.app` on macOS, `%ProgramFiles%\GraXpert` on
Windows). Set `PSF_GUARD_GRAXPERT=off` to leave it out.

- **Smoothing** sets how smooth the background model is, from 0, which
  follows the sky most closely, to 1.
- **Correction** subtracts the model from the input, or divides the input
  by it. Division suits a gradient that scales with the signal, such as
  vignetting.

GraXpert runs once for each input, which takes about ten seconds for a
26-megapixel stack. Studio keeps each result by the input, GraXpert's
version, its model's version and these settings, so running the tools
again with the same settings does not start GraXpert.

## Bring out faint light that fills the frame

A Layered or Layered, HDR stretch treats the middle brightness of the
frame as background. Where a nebula or galaxy fills most of the frame,
that middle brightness is part of the object, and its faint parts come
out too dark. **Faint light** measures the background from the darkest
areas instead.

1. Select an input's Stretch step.
2. Raise **Faint light** to show more of the faint parts, or lower it if
   the background looks gray or a bright core loses detail.

A new stretch starts at 0.5, and 0 turns it off. A picture you already
have stays at 0 until you change it. In a frame that is mostly sky, the
slider changes little. If the background is uneven, correct it with
**Background extraction** first: the stretch takes the brighter end of a
gradient for faint light.

## Hold bright stars and cores below white with a Masked stretch

A **Masked** stretch brightens the faint parts of an input about as far
as the other kinds do, and holds the bright parts below white. A bright
star or a galaxy's core keeps its structure, and none of it is clipped
to white. The result has less contrast than the other kinds give, and a
bright star has a small core in a wide halo. Most pictures need a Curves
step or a second Stretch step after it.

1. Select an input's Stretch step.
2. Under **Stretch**, choose **Masked**.
3. Set **Background**, the brightness the stretch brings the sky to. It
   starts at 0.125.
4. Leave **Iterations** at 100 to start with. The stretch reaches
   **Background** in that many passes. More passes hold the bright parts
   back slightly more. For a very dark sky PSF
   Studio runs more passes than you set, because too few would draw some
   midtones darker than the tones below them.

As an input's first stretch, Masked works on the input's whole range, up
to its brightest sample. Core compression does not apply to it, so PSF
Studio hides the **Core compression** controls. **Sky floor** applies as
it does for the other kinds.

On red, green and blue that are color calibrated together, a first
Masked stretch follows the luminance of the three inputs, so a bright
star keeps its color. Choose Masked for each of the three inputs. A color
input that is not calibrated with the other two is stretched by itself,
which lowers the color of bright stars.

Under a luminance layer, Masked color can show less star color than
**Layered, HDR** color. The luminance layer brightens each color pixel to
the luminance's level, and a star held back by Masked can be brightened
past white. To keep the most star color, use Masked for the luminance
input as well. The **LRGB with a Masked stretch** recipe does this for
you.

### Start an LRGB picture with a Masked stretch

Choose the **LRGB with a Masked stretch** recipe to start an LRGB picture
that keeps the most star color; see [Choose a recipe](#choose-a-recipe).
The recipe:

- makes the same layers as **LRGB**;
- changes the first Stretch step of luminance, red, green and blue to
  **Masked**, with a **Background** of 0.20;
- adds a **Curves** layer on top of the picture, because a Masked stretch
  leaves a picture low in contrast.

The Curves layer darkens the sky from 0.20 to about 0.15, which is where
the other recipes start the sky. To change the contrast, select the Curves
layer and move **Amount**.

A Stretch step that is already Masked keeps its settings. A picture that
already has a Curves layer outside every part gets no second one.

In a picture you have already worked on, **Masked stretch with a Curves
layer** under **Add to this picture** makes the same two changes and
keeps your layers; see
[Add one thing to a picture without starting again](#add-one-thing-to-a-picture-without-starting-again).

Choosing another recipe afterwards does not undo these changes: the four
Stretch steps stay Masked and the Curves layer stays. To go back, use
Undo, or choose another kind in each Stretch step and remove the Curves
layer.

### Give a bright core a second stretch

A stretch that shows faint nebula often turns a galaxy's core, or the
middle of a bright nebula, white. PSF Studio can stretch the luminance a
second time, more gently, and show that stretch only in the core. The
rest of the picture keeps the first stretch.

The picture needs a luminance part. For a picture of red, green and
blue alone, add one first with **Synthetic luminance from RGB**; see
[Add one thing to a picture without starting again](#add-one-thing-to-a-picture-without-starting-again).

1. Click **Picture setup** at the foot of the tree. Under **Add to this
   picture**, click **Second stretch for a bright core**, then click
   **Make these changes**.
2. In the luminance part, select the new layer. Its name ends in
   **bright core**.
3. Click **Match at the edge**. PSF Studio measures the picture, which
   takes a few seconds for a large one, then sets the **Background**
   of the layer's stretch.

The recipe adds two things:

- A layer over the luminance layer, in the same part. It shows the same
  input **Before stretch**, and has an **Output stretch** step of
  its own, a **Masked** stretch. That step is the only stretch the
  layer has, and it holds bright areas below white.
- A mask named **Bright core of** the input. The mask is the input as
  its first stretch draws it, raised to a **Reach** of 3 and smoothed by
  32 pixels. It shows the new layer where the first stretch is near
  white, and fades out over a wide edge.

The first stretch and every other step stay as they are. Outside the
mask the picture does not change.

**Match at the edge** makes the join between the two stretches
invisible. Where the mask is between 5% and 25%, PSF Studio compares
the brightness of the new layer with the picture beneath it, and looks
for the **Background** at which the two are the same. Without the
match, a layer that is darker or brighter there shows as a ring around
the core. Under the button, PSF Studio shows the Background it set and
the brightness at the edge.

When no Background from 0.05 to 0.50 makes the two the same, PSF Studio
sets the closest one and explains which way the layer still differs,
with what to change.

To change the result:

- To make the core brighter or flatter, change the layer's **Opacity**,
  or select the layer's **Output stretch** step and change its
  settings.
- To change where the second stretch shows, select the mask under
  **Masks**. A higher **Reach** keeps the mask to the brightest part of
  the core. You can also paint on the mask.
- Click **Match at the edge** again after you change the mask or the
  first stretch, because the brightness at the edge has changed. PSF
  Studio measures only when you click.

#### Show an input before its stretch on any layer

A layer usually shows its input after the input's Stretch steps. A layer
or a group that has an **Output stretch** step of its own, turned on,
also has an **Input shown** choice:

- **After stretch**: the layer's Output stretch stretches the
  stretched input a second time.
- **Before stretch**: the layer's Output stretch is the only
  stretch the layer has. Use this to stretch one input in two ways on
  two layers, and join them with a mask.

A layer that shows its input before its stretch does not take the
input's steps that come after the stretch. Add those steps to the layer
itself when you want them there.

When you select one of a layer's own steps, the pane shows all of the
layer, without its mask. The step works on all of the layer, and a
stretch that PSF Studio works out from the layer is worked out from all
of it.

## Use a super luminance in an LRGB picture

Your red, green and blue stacks show the same light as your luminance
stack. A super luminance adds all four together while they are still
linear. The result has less noise than the luminance stack alone, and
PSF Studio gives it to you as an input named **Super luminance**.

Choose the **LRGB with a super luminance** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs a luminance
input and at least one of red, green and blue.

In an LRGB picture you have already worked on, choose **Super
luminance** under **Add to this picture** instead. Your parts, layers
and steps stay, and the luminance part shows the new input; see
[Add one thing to a picture without starting again](#add-one-thing-to-a-picture-without-starting-again).

The recipe makes the **Color** part and, above it, the **Super
luminance** part, which shows the new input in white with the
**luminance** blend. The recipe also adds three things to the **Inputs**
section:

- the **Super luminance** input;
- a **Weighted sum** step under it, which sets how much each stack
  counts;
- a **Stretch** step under it, of the kind every input starts with.

The Super luminance input is made when the tools run. Until then the
part is empty and the toolbar lists the input. If automatic runs are
off, click **Run tools**.

Your luminance stack stays in the **Inputs** section. No layer shows it
by itself any more: its light is in the sum.

### Set each stack's weight

Select the **Weighted sum** step under the Super luminance input.

- **Weights** is **Measured** at first. PSF Studio matches red, green
  and blue to the luminance stack's brightness and sky, measures each
  stack's noise, and gives each stack the weight that leaves the least
  noise in the sum. A deep luminance stack gets most of the weight.
  The brightness is read from the stars and other bright light the
  stacks share, so a star is as bright in the sum as in the luminance
  stack.
- Choose **Set by hand** to set a weight for each stack yourself. The
  weights are shares: 0.5 and 0.5 count the same as 1 and 1. Set a
  weight to 0 to leave that stack out.

Under the controls, PSF Studio shows the weights the input was last
made with, and how the sum's noise compares with the luminance
stack's. A value of 0.80 means the sum has 0.8 times the noise.

A change makes the Super luminance input again when the tools run.

### What the super luminance is made from

The sum adds each stack as its own Linear steps leave it. Sharpen the
luminance stack and reduce its noise as before. Remove the stars from
all four stacks or from none: a sum of stacks with stars and stacks
without has faint stars.

A super luminance is not the same image as the luminance stack with
less noise. A clean color stack counts for more than a noisy one, so
an object that shines mostly in the color of a clean stack is a little
brighter than in the luminance stack, and an object in the color of a
noisy stack is a little fainter. Stars keep their brightness. Compare
the result with the **LRGB** recipe's, and set the weights by hand to
change the balance.

Where a bright star is saturated in the luminance stack, the sum is
held at the luminance stack's brightest value, so the star's center
stays white.

Leave narrowband stacks out of a super luminance. They show different
light, so they change how bright each part of the picture is. To add
hydrogen to an LRGB picture, see the **LRGB with emission lines**
recipe.

A color stack with much softer stars than the luminance stack makes
the sum's stars softer. Set that stack's weight to 0, or compare the
**LRGB** recipe's result with this one at 100%.

To add a super luminance to a picture you already have, click
**Picture setup** and choose **Super luminance** in the **Add part**
menu. You can also select the luminance, red, green or blue input in
the **Inputs** section, click **Step** in the **Add** row and choose
**Super luminance**. That adds the input with no layer; add it to a
part yourself.

Choosing a recipe that does not show the Super luminance input removes
the input and its steps.

### Make a luminance when you have no luminance stack

A picture with red, green and blue and no luminance stack can use the
sum of the three colors as its luminance. You can then sharpen the
luminance and reduce its noise lightly, and reduce the noise of the
color more.

Choose the **RGB with a synthetic luminance** recipe. It adds an input
named **Synthetic luminance from RGB**, with a **Weighted sum** step
and a **Stretch** step, and a part of the same name above the **Color**
part. The Weighted sum step works as it does for a super luminance,
with red as the stack the others are matched to.

## Bring the inputs of a group to one level

Narrowband lines differ a great deal in brightness: oxygen is often many
times fainter than hydrogen. Red, green and blue differ less, but
seldom match. A **Linear fit** step brings the inputs of a group to one
level while they are still linear, so that a stretch of them together
keeps their balance. The groups are red, green and blue, and the lines
(SII, Ha and OIII).

1. Select one of the group's inputs in the **Inputs** section, such as
   Ha.
2. Click **Step** in the **Add** row and choose **Linear fit of SII, Ha,
   OIII**. The menu lists the group's inputs that the picture has. A
   group takes one Linear fit.
3. Select the **Linear fit** step under the input, and choose an input
   under **Fit to**. Each of the group's other inputs is multiplied and
   shifted until it matches that input, which stays as it is. A new step
   fits to Ha, or to G for red, green and blue.

The fit does two things to each input:

- **It multiplies the input** so that its light is as bright as the same
  light in the input it is fitted to.
- **It shifts the input** so that its sky is at the level of the other
  input's sky. PSF Studio reads each input's sky from the darkest part
  of its frame. The two skies then meet even when one line fills the
  frame with faint light and the other is nearly empty, as hydrogen and
  oxygen often are. In a frame with no empty sky at all, the faintest
  light of each input is brought to one level instead.

Fit to the strongest line. That is usually Ha; choose OIII for an object
that is brighter in oxygen. A fit adds no signal: a faint input brought
up to a bright one brings its noise up with it.

The inputs are fitted again when the picture is prepared: the tools run
automatically, or when you click **Run tools** if automatic runs are
off.

A fit matters most for inputs that are stretched together: inputs whose
stretches are linked, or a group of layers set to **Stretch**: **After
combining**. An input stretched by itself is brought to the same sky
level with or without a fit.

## Link the stretches of inputs

Each input's first Stretch step is worked out from that input alone. It
brings the input's sky to **Background**, so every input ends with its
sky at the same level. That suits inputs whose skies are equally empty.

It does not suit a frame that one input fills. Where faint hydrogen
covers the frame and oxygen's sky is empty, a stretch of hydrogen alone
treats the faint hydrogen as sky and darkens it to the level of oxygen's
sky. Red and teal at one level make gray, where the picture should be
red.

Linked stretches are worked out from the linked inputs together, as if
the inputs were one image. An input that is brighter everywhere stays
brighter.

1. Select the first Stretch step of an input, such as Ha.
2. Under **Link with**, click each input to link, such as OIII. An
   input's button is on while the input is linked.

PSF Studio gives the linked inputs the settings of the step you
selected: the kind of stretch, its settings, **Sky floor** and **Core
compression**. After that, a change to one linked Stretch step changes
the others as well.

To stretch an input by itself again, click its button under **Link
with** once more. The input keeps the settings it has. A group left with
one input ends.

- Only an input's first Stretch step can be linked. A later Stretch step
  of the same input works on what the first one left.
- An input whose first Stretch step is off is not part of a group until
  the step is on again.
- Red, green and blue that color calibration matched are already
  stretched together. A link does not change how those three are
  stretched.
- A group of layers set to **Stretch**: **After combining** is the other
  way to give several inputs one stretch. It combines the inputs first
  and stretches the result, and its inputs have no Stretch step of their
  own. A link keeps each input's Stretch step, so every kind of stretch
  stays available, and it works for inputs in different parts of the
  picture.

## Add sulfur in gold to a narrowband picture

A picture of hydrogen, oxygen and sulfur can start as two colors with a
third added on top. Hydrogen is red and oxygen is teal. Sulfur is added
in gold, only where the sulfur is bright. The picture has no green in
it, so it needs no Green reduction.

Choose the **Narrowband with sulfur in gold** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs Ha, OIII and SII
inputs. **Narrowband with sulfur in gold and RGB stars** also adds the
stars in their true colors, and needs red, green and blue inputs as
well.

The recipe makes three layers in the **Nebula** part:

- **Ha as red** and **OIII as teal**, added together. Red and teal at
  one level make gray, so the sky is neutral where both lines are empty,
  and faint hydrogen shows in red above it.
- **SII as gold** on top, with the **screen** blend. It has two steps of
  its own: a **Black point** set to 0.25, and a **Curves** step after
  it, which adds contrast so the gold stays on the brightest sulfur.

The same layers are the **HOO, SII in gold** palette in the part's
**Palette** menu. **SOO, Ha in gold** puts sulfur in red and adds
hydrogen in gold.

The recipe also changes four steps. The palette alone changes none of
them.

1. **It adds a Linear fit of the lines, with Fit to set to Ha.** Oxygen
   is usually much fainter than hydrogen. The fit brings oxygen and
   sulfur to hydrogen's level before the stretch, so oxygen shows in
   teal where it is the stronger line. It also brings oxygen's sky to
   the level of hydrogen's sky, which is what makes the picture's sky
   neutral. Without the fit the picture is red, with no teal. See
   [Bring the inputs of a group to one level](#bring-the-inputs-of-a-group-to-one-level).
2. **It links the first Stretch steps of Ha and OIII**, so the two are
   stretched together; see
   [Link the stretches of inputs](#link-the-stretches-of-inputs). The
   Stretch step of OIII takes the settings of the Stretch step of Ha,
   and SII keeps a stretch of its own.
3. **It gives the Nebula part a Multiscale HDR step**; see
   [Show detail in a bright center](#show-detail-in-a-bright-center).
4. **It gives the Nebula part a Color mixer step** with **Aqua**'s
   **Hue** at 0.5, which turns oxygen's teal toward blue; see
   [Make the oxygen bluer or greener](#make-the-oxygen-bluer-or-greener).

Choosing a recipe other than the two gold recipes ends the link, so the
next palette starts from lines stretched apart. If you changed which
inputs are linked, your link stays. To stretch the two lines apart
yourself, select the Stretch step of Ha and click **OIII** under **Link
with**.

The Linear fit stays when you choose another recipe. Lines that are
stretched apart look almost the same with it as without it. To remove
it, select **Linear fit** under one of the lines in the **Inputs**
section, click the trash can at the bottom of the panel on the right, and
click **Remove**.

### Make the sky red or neutral

The recipe starts with a neutral sky. In a field that hydrogen fills, a
red sky can suit the picture better: the faint hydrogen then reads as a
red glow across the frame.

- **For a red sky**, give the **OIII as teal** layer a **Black point**
  step, as [Set a layer's black point](#set-a-layers-black-point)
  describes, and raise **Amount** until the sky loses its teal. About
  0.15 is where a stretch puts the sky. The sky then keeps hydrogen's
  red alone.
- **For a darker neutral sky**, add a **Black point** step to the
  **Nebula** part. It darkens both lines together, so the sky stays
  neutral.

A picture made with the gold recipe before this change keeps the
**Black point** on its **OIII as teal** layer, and its red sky. Remove
that step, and run the tools so the lines are fitted again, for a
neutral sky.

### Change how much gold shows

Open the **SII as gold** layer in the tree.

- **Show gold in fainter parts, or only in the brightest.** Select the
  layer's **Black point** step and move **Amount**. A lower Amount shows
  gold in fainter sulfur. A higher Amount keeps gold to the brightest
  sulfur. Below about 0.2 the sulfur's sky starts to tint the picture's
  sky.
- **Make the gold brighter.** Give the layer an **Exposure** of its own,
  as [Set a layer's black point](#set-a-layers-black-point) describes for
  Black point.
- **Make the gold weaker everywhere.** Lower the layer's **Opacity**.
- **Spread the gold wider, or keep it to the ridges.** Select the
  layer's **Curves** step and move **Amount**. A lower Amount spreads
  gold over fainter sulfur. A higher Amount keeps it to the brightest
  ridges and leaves the center its own color.
- **Change the color.** Change the layer's **Color**. Orange suits a
  picture that is already strongly red.

### Make the oxygen bluer or greener

Oxygen's layer is teal, which is half green and half blue. The recipe
moves it toward blue after the layers are combined, with a **Color
mixer** step on the **Nebula** part. Changing the color of the **OIII as
teal** layer does not work as well: a bluer layer adds to violet where
hydrogen's red is bright too.

Select the **Color mixer** step under the **Nebula** part and move
**Hue** under **Aqua**:

- 0 leaves oxygen teal.
- 0.5, where the recipe starts, makes it a pale blue.
- Toward 1 the brightest oxygen turns violet in patches.
- Below 0 it turns green.

**Saturation** under **Aqua** makes the oxygen's color stronger or
weaker without changing hydrogen or sulfur.

If the bright parts of the picture turn white, the three stretches are
too bright to add together. A **Masked** stretch of each input keeps
them below white, but it also flattens the faint parts of the picture;
see
[Hold bright stars and cores below white with a Masked stretch](#hold-bright-stars-and-cores-below-white-with-a-masked-stretch).

To check, select **Final picture** and read the line under the
histogram that starts with **Bright**. It shows the share of pixels with
a channel above 0.8 and none at white. Above 0.8 a pixel has little room
left for color. Stars are always among those pixels, so the number is
never zero; a large area of nebula among them means the colored parts
are stretched too bright.

### Show detail in a bright center

Three lines added together are brightest where the nebula is brightest,
and the detail there fades toward white. The gold recipes give the
**Nebula** part a **Multiscale HDR** step, which darkens large bright
areas and keeps the fine detail in them.

Select the step under the **Nebula** part to change it:

- **Amount** sets how far bright areas are darkened. 0 turns the step
  off.
- **Starts at** sets how bright an area must be before the step darkens
  it. The recipe starts it at 0.5, lower than a new step's 0.6, because
  the sulfur added on top brightens the center.
- **Scale** sets the size of an area, in pixels. Raise it for a large
  nebula that fills the frame.
- **Detail** adds contrast to the fine detail in the areas the step
  darkens.

The palette alone does not add the step. To add it to a part yourself,
select the part, click **Adjustment** in the **Add** row above the
layers and choose **Multiscale HDR**, then choose the part under
**Applies to**.

### How this differs from Foraxx

Both palettes make gold and teal with no green.

- **SHO, Foraxx** mixes the lines by their brightness. Gold appears
  where hydrogen and oxygen overlap. It has no settings.
- **HOO, SII in gold** keeps the red and teal picture and adds light.
  Gold appears where the sulfur is bright, and hydrogen alone stays
  red. You set how much sulfur shows.

Choose the gold palette when the sulfur stack is faint or noisy: only
its bright parts are added.

## Color a narrowband picture's stars from Ha and OIII

A narrowband picture with no red, green and blue stacks can still have
stars in color. The stars of hydrogen and oxygen make a color picture of
the stars: red from hydrogen, blue from oxygen, and green from both. A
star that is equally bright in both lines is white, and the others range
from orange to blue.

Choose the **Narrowband with stars colored from Ha and OIII** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs Ha and OIII
inputs, and a star removal tool; see
[Install catalogs and models](#install-catalogs-and-models).

The recipe makes the **Nebula** part and, above it, the **Stars from Ha
and OIII** part:

- The part shows the stars the tool removed from Ha and from OIII, with
  the **screen** blend, so the stars add light and their dark sky adds
  none.
- The two layers use the **HOO, green from both** palette. Green is 0.3
  of hydrogen and 0.7 of oxygen.
- One **Star stretch** step stretches the stars of Ha and OIII
  together. A star keeps the ratio of the two, which is its color. Raise
  the step's **Amount** for larger and brighter stars.

To add the part to a picture you already have, click **Picture setup**
at the foot of the tree and choose **Stars from Ha and OIII** in the
**Add part** menu. The **HOO, green from both** palette
also works for a nebula: choose it in a **Nebula** part's **Palette**
menu.

For more color in the stars, add a **Saturation** adjustment and choose
the part under **Applies to**.

## Remove stars after the stretch

A Star removal step can run before the stretch or after it. Choose with
**Removes stars** in the step's inspector. A step whose tool is the
Seiza star removal model runs before the stretch only; see
[Remove stars with the Seiza star removal model](#remove-stars-with-the-seiza-star-removal-model).

- **Before the stretch**: the tool reads the linear stacks. The stars it
  removes become inputs of their own, such as **Ha stars**, which a part
  of the picture shows. You stretch them separately, for example with a
  **Star stretch** step.
- **After the stretch**: the tool reads the layers as you see them. The
  stars go back with the **screen** blend exactly as they were, so the
  stars and the picture need no matching. The stars have the picture's
  own colors: in an SHO picture they are the colors SHO gives stars.

To remove stars after the stretch:

1. Select the **Star removal** step under one of its inputs.
2. Under **Removes stars**, click **After the stretch**. PSF Studio
   moves the step into the layer stack:
   - A step for a group of stacks, such as Ha, OIII and SII, becomes a
     **Star removal** layer above the layers that show those inputs, in
     their part. A layer named **Stars it took out** goes right above it.
   - A step for one input that one layer shows becomes that layer's own
     step, and the stars go back over that layer.
3. Click **Run tools**, unless tools run automatically.

When the picture already showed the stars the step removed, **Stars it
took out** is shown. When it did not, because the picture takes its
stars from red, green and blue, the layer starts hidden. Click its eye
to show those stars.

PSF Studio removes what the stars inputs needed: the layers that showed
them, a part left with no layer, and a **Star stretch** that applied to
them alone. **Undo** brings all of it back.

What to do next:

- **Change the picture without its stars.** Add a layer between **Star
  removal** and **Stars it took out**, such as **Curves** or
  **Saturation**. It changes the starless picture only.
- **Make the stars smaller or dimmer.** Select **Stars it took out** and
  lower its **Opacity**, or add a **Curves** step to that layer.
- **Stretch gently before the removal.** What is black before the stars
  are removed stays black in the starless picture. Keep the sky above
  black in the inputs' Stretch steps and add contrast above the **Star
  removal** layer.

The tool runs again when a stretch or a layer beneath it changes,
because it reads their result.

To go back, select the **Star removal** layer and click **Before the
stretch**. The step returns to the inputs its layers show. After the
next run, PSF Studio adds a layer for the stars, unless the picture
already has a stars layer.

The stars go back exactly over a **Star removal** layer. A layer's own
Star removal step screens its stars over the whole stack beneath, which
is exact when that layer covers what is beneath it, as a luminance layer
does.

## Use hydrogen as luminance in a narrowband picture

A narrowband picture has no luminance stack. Hydrogen is usually the
line with the least noise and the most detail, so it can do the same
job: it sets the brightness, and the palette sets only the color.

Choose the **Narrowband with hydrogen as luminance** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs an Ha input.

The recipe makes the **Nebula** part and, above it, the **Luminance from
Ha** part. The part shows Ha in white with the **luminance** blend, at
an **Opacity** of 0.7.

- **Opacity** sets how much of the brightness comes from hydrogen. At 1
  the brightness is hydrogen's alone, and gas that shines only in oxygen
  or sulfur goes dark. Lower it to keep more of that gas.
- The colors now matter less for detail. You can reduce noise more
  strongly on the **Nebula** part than you could without the luminance.
- If the picture loses color, add a **Saturation** adjustment and
  choose the **Nebula** part under **Applies to**.

The **Luminance from Ha** part shows Ha as its Stretch step leaves it.
For a luminance with more contrast than the color, add a **Curves** or
**Multiscale HDR** adjustment and choose the part under **Applies to**.

To add the part to a picture you already have, click **Picture setup**
at the foot of the tree and choose **Luminance from Ha** in the **Add
part** menu.

## Make a synthetic luminance for a narrowband picture

Hydrogen as luminance darkens gas that shines only in oxygen or sulfur.
A synthetic luminance keeps that gas bright: PSF Studio adds Ha, OIII
and SII together while they are still linear, and gives you the result
as an input named **Synthetic luminance**. For a picture with luminance,
red, green and blue stacks, see
[Use a super luminance in an LRGB picture](#use-a-super-luminance-in-an-lrgb-picture).

Choose the **Narrowband with a synthetic luminance** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs an Ha input and
at least one of OIII and SII. When the picture also has red, green and
blue, **Narrowband with a synthetic luminance and RGB stars** puts the
stars in their true colors on top.

The recipe makes the **Nebula** part and, above it, the **Synthetic
luminance** part, which shows the new input in white with the
**luminance** blend at an **Opacity** of 0.7. The recipe also adds three
things to the **Inputs** section:

- the **Synthetic luminance** input;
- a **Weighted sum** step under it, which sets how much each narrowband
  input counts;
- a **Stretch** step under it, of the kind every input starts with.

The Synthetic luminance input is made when the tools run. Until then
the part is empty and the toolbar lists the input. If automatic runs
are off, click **Run tools**.

### Set each input's weight

Select the **Weighted sum** step under the Synthetic luminance input.

- **Weights** is **Measured** at first. PSF Studio measures the signal
  and the noise of Ha, OIII and SII and gives a clean input a large
  weight and a noisy input a small one. Stars do not count as signal.
- Choose **Set by hand** to set a weight for each input yourself. The
  weights are shares: 0.5 and 0.5 count the same as 1 and 1. Set a
  weight to 0 to leave that input out. Start near 0.45 for Ha, 0.45 for
  OIII and 0.1 for SII, and lower the weight of an input whose noise
  shows in the picture.

Under the controls, PSF Studio shows the weights the input was last
made with and each input's measured signal over noise.

Before the inputs are added, PSF Studio subtracts each one's sky level
and brings each one to hydrogen's brightness. A faint OIII stack
therefore counts as much as its weight, not as little as its
brightness. The sum keeps hydrogen's sky level.

A change makes the Synthetic luminance input again when the tools run.

### What the synthetic luminance is made from

The sum adds Ha, OIII and SII as their own Linear steps leave them.
Remove their stars, or reduce their noise, and the synthetic luminance
has no stars and less noise. It takes no processing tools of its own:
put a tool on Ha, OIII or SII.

The Synthetic luminance input has its own Stretch steps, so you can
make the luminance brighter than the color or give it more contrast.
For more, add a **Curves** or **Multiscale HDR** adjustment and choose
the **Synthetic luminance** part under **Applies to**.

To add a synthetic luminance to a picture you already have, click
**Picture setup** and choose **Synthetic luminance** in the **Add part**
menu. You can also select Ha, OIII or SII in the **Inputs** section,
click **Step** in the **Add** row and choose **Synthetic luminance**.
That adds the input with no layer; add it to a part yourself.

Choosing a recipe that does not show the Synthetic luminance input
removes the input and its steps.

## Fill a burnt-out center from narrowband

A long exposure of a very bright nebula in red, green and blue can leave
its center white, with no detail. Narrowband stacks of the same field
pass far less light and still show the center.

Choose the **RGB with a narrowband core** recipe; see
[Choose a recipe](#choose-a-recipe). The picture needs red, green and
blue inputs, and Ha and OIII.

The recipe makes three parts:

- **Color**, the picture from red, green and blue.
- **Nebula** above it, with the **HOO, red and teal** palette. Its
  colors are near those the same gas has in red, green and blue.
- **RGB stars** on top.

The **Nebula** part is behind a mask named **Bright core**. The mask is
made from red, green and blue: it is white where all three are near
white and dark everywhere else, and it is smoothed so its edge does not
show. The narrowband picture therefore shows only in the center.

To change where the narrowband shows, select **Bright core** under
**Masks** in the tree:

- **Reach** above 1 keeps the narrowband to the very brightest part.
  Below 1 it spreads further out.
- **Smoothing** sets how soft the edge is.
- Paint on the mask to add or remove an area by hand.

Match the two pictures where they meet: change the **Nebula** part's
**Opacity**, or the stretch of Ha and OIII, until the center does not
look pasted in.

## Fill a saturated core from short exposures

The core of a bright nebula or galaxy can be saturated in a stack of
long exposures: it is as bright as the camera can record, so it has no
detail. A second stack of the same filter, made of short exposures,
still shows the core. PSF Studio can join the two.

1. Open the picture with both stacks, such as a long and a short stack
   of luminance. Both must be of the same filter. Studio opens the
   second as an input of its own, named for its exposure length or
   numbered: see
   [A target with several stacks of one filter](#a-target-with-several-stacks-of-one-filter).
2. In the tree, select the **Channel stack** row of the long stack.
3. Under **Saturated parts**, set **Fill from** to the short stack.
4. Click **Run tools**.

PSF Studio matches the brightness of the two stacks and blends from one
to the other, so no edge shows. The rest of the picture keeps the long
stack, which has less noise. For a color picture, do the same for red,
green and blue.

After the tools run, a line under **Fill from** shows how much of the
stack came from the short one, or why none did. The short stack is not
used when its brightness cannot be matched to the long one's, or when
its core is saturated as well.

## Set a layer's black point

**Black point** makes the dark parts of a layer or of the picture black
and spreads the rest over the whole range. **Amount** is the brightness
that becomes black, from 0 to 0.9.

- On one layer, it keeps only the layer's bright parts in the picture.
- On the picture, it darkens the sky and adds contrast.

A new Black point starts from the sky of what it changes. PSF Studio
samples the picture just before the step and sets **Amount** 2.7
standard deviations of the sky's pixels below the sky, in the darkest
channel. The sky darkens, and only a few of every thousand of its pixels
become black. When a stretch has already made the sky black, Amount
starts at 0 and the step changes nothing until you raise it. When the
sky cannot be measured, Amount starts at 0.1, as does a Black point
added from PSF Guard's web page.

To set one layer's black point:

1. Select the layer in the tree.
2. In the **Add** row above the layers, click **Adjustment** and choose
   **Black point**. PSF Studio adds the adjustment right above the
   layer.
3. Under **Applies to**, choose the layer. The adjustment moves under the
   layer in the tree and changes that layer alone.
4. Move **Amount**.

To set the picture's black point, select **Final picture**, then click
**Adjustment** and choose **Black point**. With no layer selected, PSF
Studio adds the adjustment on top of every layer.

Brightness above white, in a picture with HDR headroom, is not changed.

## Add contrast with the soft light and overlay blends

A layer's **Blend** menu has two blends that add contrast from the
layer. Both leave the picture unchanged where the layer is mid gray.

- **soft light** brightens the picture where the layer is brighter than
  mid gray and darkens it where the layer is darker. The change is
  gentle.
- **overlay** does the same more strongly. It darkens the picture's
  dark parts and brightens its bright parts.

A layer that is black over the sky darkens the whole sky with either
blend. Give the layer a mask that limits it to the area you want to
change.

## Add a glow around bright nebula

A **Glow** step adds a soft light around the bright parts of the
picture. PSF Studio blurs a copy of the bright parts and adds it back as
light. Bright nebula gains a halo, and the faint parts beside it get
brighter. Sky far from anything bright stays as dark as it was.

1. Select the part to add the glow to, such as **Nebula**. Stars glow
   too, so choose a part without stars.
2. Click **Adjustment** in the **Add** row above the layers and choose
   **Glow**. Choose the part under **Applies to**.
3. Raise **Amount**. A new step starts at 0, which changes nothing.

The step has three settings:

- **Amount** sets how much light is added. At 1 the blurred copy is
  added in full.
- **Radius** sets how far the light spreads, in pixels of the picture,
  from 1 to 64.
- **Black point** sets how bright a part must be to glow. Nothing darker
  than it adds light. Raise it until the sky stays dark.

The glow is never brighter than white: an area that is already white is
left as it is. In an HDR picture, an area above SDR white is left as it
is too, and it glows no more than white does.

A view zoomed in on part of the picture shows the glow of what is in
view. An export has the glow of the whole picture.

A Studio picture on the web has the step as well: select **Final
picture**, choose **Glow** in the menu beside **Add step**, and click
**Add step**. The step is added on top of every layer.

## Add contrast to detail of one size

Two sliders of a **Tone and color** step raise the contrast of detail:
**Texture** for fine detail and **Clarity** for larger structure. The
slider under each one sets how large that detail is, in pixels of the
picture.

1. Select the part to change, such as **Nebula**.
2. Click **Adjustment** in the **Add** row above the layers and choose
   **Tone and color**. Choose the part under **Applies to**.
3. Raise **Clarity** or **Texture**.
4. Change the scale under the slider you raised. **Clarity scale** runs
   from 8 to 256 pixels and starts at 48: lower it for fine dust lanes
   and raise it for broad clouds. **Texture scale** runs from 1 to 12
   pixels and starts at 3.

A scale changes nothing while the slider above it is at 0.

Texture and Clarity also change the sky's noise. To keep the sky as it
is, give the step a mask.

## Bring out flat detail with local histogram equalization

**Local histogram equalization** brings out detail in a part of the
picture that looks flat, such as a bright core or a dust lane. It raises
the contrast inside a square around each pixel, and keeps that square's
brightness.

1. Select the part to change, such as **Nebula** or **Luminance**.
2. Click **Adjustment** in the **Add** row above the layers and choose
   **Local histogram equalization**. Choose the part under **Applies
   to**.
3. Set **Amount**, which is how much of the change is made. A new step
   starts at 0.5.

The other two settings:

- **Contrast limit** is the most the contrast may rise. At 2 it doubles
  at most. Raise it for stronger detail, and lower it when noise starts
  to show.
- **Radius** is half the width of the square, in pixels of the picture.
  A small square brings out fine detail; a large one brings out broad
  shapes.

The step makes noise stronger too. Give it a mask so it changes only the
bright part: a mask by brightness, or
[a mask of the object](#make-a-mask-of-a-galaxy-nebula-or-cluster).

## Remove colored speckle from the sky

A sky that is stretched hard is often speckled with red, green and blue.
**Color noise reduction** takes that color out. Each pixel takes the
color of the pixels around it and keeps its own brightness, so the sky
keeps its fine grain and does not look smeared.

1. Select the final picture, or a part in color.
2. Click **Adjustment** in the **Add** row above the layers and choose
   **Color noise reduction**.
3. Raise **Amount** until the speckle is gone. A new step starts at 0.7.

The other two settings:

- **Radius** is how far around each pixel the step reads, in pixels of
  the picture. Raise it when the patches of color are large.
- **Protect above** keeps the color of everything brighter than this, so
  the nebula and the galaxy keep theirs. Lower it to protect more of the
  picture.

The step does not change a star's color, and does not spread it into the
sky. To reduce the grain too, run a noise model on the inputs; see
[Install catalogs and models](#install-catalogs-and-models).

## Bring out dark nebulae and dust lanes

A **Multiscale HDR** step can darken areas that are darker than their
surroundings, so a dark nebula or a dust lane stands out from what is
behind it. Areas as bright as their surroundings, or brighter, stay as
they are.

1. Select the part to change, such as **Nebula**.
2. Click **Adjustment** in the **Add** row above the layers and choose
   **Multiscale HDR**. Choose the part under **Applies to**.
3. Beside **Areas**, choose **Dark structure**. A new step starts on
   **Bright**, which changes bright areas instead; see
   [Show detail in a bright center](#show-detail-in-a-bright-center).

The step then has three settings:

- **Amount** sets how much darker the dark areas get. At 0 the step
  changes nothing.
- **Scale** sets the size, in pixels of the picture, of the surroundings
  each area is compared with. Raise it for a broad cloud and lower it
  for a thin lane.
- **Protect below** keeps the darkest sky as it is. The step changes
  nothing where the surroundings are darker than this. Raise it if the
  empty sky turns blotchy. To set it from the picture, click the
  eyedropper beside it, then click the sky.

To change one cloud and nothing else, paint a mask on the step.

You can use both kinds in one picture: add one Multiscale HDR step for
the bright center and another for the dark structure.

## Limit a layer to one color with a mask

A mask can select one color of the picture: the blue parts, the red
nebula, or everything with little color. A layer or an adjustment behind
the mask then applies only there. Use it to raise the saturation of weak
color and leave strong color alone, to keep a blue area as it is when
you add hydrogen, or to change only the stars of one color.

1. Select the layer or the adjustment to limit. In the inspector, under
   **Mask**, **Computed from inputs**, click **New mask for this layer**.
   PSF Studio adds a mask, puts the layer behind it and selects the
   mask.
2. Under **1 · Computed from**, click **Select a color**. The mask
   starts with blue.
3. Choose the color: click a name beside **Hue**, such as **Red**, or
   drag the **Hue** slider. To set a hue to a tenth of a degree, click
   the number, type it and press Return.
4. Set **Width**, which is how much of the color wheel around that hue
   the mask includes. 60° is one color. At 360° the mask includes every
   hue, and only saturation and brightness select.
5. Set **Saturation from** and **Saturation to**, which is how strong
   the color must be. 0 is gray and 1 is a pure color. For weak color
   only, set **Saturation to** to about 0.25.
6. Set **Brightness from** above the sky. Dark sky has no real color,
   only noise, so a mask that includes it is speckled. Raise
   **Brightness from** until the sky is black in the mask.
7. **Soft edge** fades the mask out past these limits. At 0% the edges
   are hard.

The canvas shows the mask beside the picture while the mask is
selected. White is where the layer applies.

To use the inverse of the mask, select the layer and choose **Weak**
under its mask. The layer then applies everywhere except that color.

**Select a color** writes the mask's **Pixel math** for you. If you edit
the pixel math yourself, or choose **Inputs** or a **Shape**, the color
controls turn off and the mask follows what you chose. Click **Select a
color** again to start over from blue.

### Which color the mask reads

The color at each pixel is made of three inputs, each after its own
Stretch step:

- red, green and blue, when the picture has them;
- otherwise SII, Ha and OIII, read as red, green and blue, as the SHO
  palette colors them;
- otherwise Ha as red, and OIII as green and blue.

Change them with **Red from**, **Green from** and **Blue from**.

This is the color of those inputs, not of the finished picture. Steps
that change color after the inputs are combined, such as a color
calibration, **Color mixer** or **Saturation**, do not move the mask.
When the picture's color differs much from its inputs' color, check the
mask against the picture before you rely on it.

### Write a color mask as pixel math

Pixel math has four functions for color:

- `hue(r, g, b)` is the color's place on the color wheel in degrees:
  red at 0, yellow at 60, green at 120, cyan at 180, blue at 240 and
  magenta at 300. A gray pixel gives 0.
- `saturation(r, g, b)` is how far the color is from gray, from 0 to 1.
- `near_hue(h, center, width, feather)` is 1 where the hue `h` is within
  half of `width` degrees of `center`, and fades to 0 over `feather`
  degrees past that. It measures the short way around the wheel, so a
  range around red works.
- `within(x, low, high, feather)` is 1 where `x` is between `low` and
  `high`, and fades to 0 over `feather` past each.

For example, `near_hue(hue(red, green, blue), 240, 60, 15) *
within(max(red, green, blue), 0.25, 1, 0.05)` selects blue pixels
brighter than 0.25.

## Grow or shrink a mask

A mask computed from inputs can be made larger or smaller by a number
of pixels. Select the mask under **Masks** in the tree and drag **Grow
by** under **2 · Adjust**:

- To the right of the middle, the white parts of the mask grow by up to
  32 pixels. A mask of stars then also covers their halos.
- To the left of the middle, the label changes to **Shrink by** and the
  white parts shrink. The mask then stays clear of the edges of what it
  covers.

PSF Studio applies the settings in this order: **Reach**, then **Grow
by**, then **Smoothing**, then the strokes you paint. To get a larger
mask with a soft edge, grow it first and then raise **Smoothing**.

A mask grown by many pixels has eight-sided shapes around single
points, because PSF Studio grows the mask along eight directions. Raise
**Smoothing** to round them.

Painted masks and masks by brightness cannot be grown.

### Make a mask of the stars

1. Remove the stars from one input, such as luminance, with a star
   removal tool; see
   [Install catalogs and models](#install-catalogs-and-models). After
   the tool runs, the tree has a row for the removed stars, such as
   **L stars**.
2. Click **New mask** under **Masks**. Under **Inputs**, choose the
   stars row and turn off the other input.
3. Choose **As stretched** under **Shape**, so that faint stars stay
   faint in the mask.
4. Raise **Grow by** until the mask covers the stars' halos, then raise
   **Smoothing** for a soft edge.

Put a layer behind this mask to change only the stars, or choose
**Weak** on the layer to change everything except the stars.

In a field crowded with stars, a mask grown by more than a few pixels
covers most of the picture. To keep only the bright stars, write the
mask as pixel math with a threshold, such as `luminance@stars > 0.3`.

### Make a mask of a galaxy, nebula or cluster

PSF Studio can make a mask of what is in your picture from a catalog of
galaxies, nebulae and clusters. Use it to sharpen a galaxy and leave the
sky alone, or to reduce noise everywhere except in the nebula.

1. Click **From catalog** in the **Masks** section of the tree. PSF
   Studio adds a mask of the largest object in the picture. It may have
   to plate solve the picture first, which can take a minute.
2. Under **1 · Catalog objects**, click each object the mask should
   cover. Click it again to leave it out.
3. Set **Size**. At 100% the mask has the size the catalog gives. Make
   it smaller to cover only the core, or larger to cover a faint halo.
4. Set **Soft edge**, which is how gradually the mask ends.
5. Select a layer or an adjustment and choose the mask under **Mask**.

To change everything except the object, choose **Weak** on the layer.

The places and sizes come from the catalog and the picture's plate
solution, not from what the picture shows. Most objects are an ellipse;
some nebulae have the outline of the nebula. Where the mask does not fit
the object, paint on it.

The object catalog is under **Catalogs and models** in
[Settings](#install-catalogs-and-models).

### Make a mask of a cloud in front of the nebula or behind it

A wide field often shows more than one thing along the same line of
sight: a dust cloud a few hundred parsecs away in front of a nebula
thousands of parsecs away, or a second nebula far behind the first. PSF
Studio can find these and make a mask of each, so you can process them
separately. For example, lift the faint dust in front without touching
the bright nebula behind it.

Each one is a **depth plane**: a nebula or a dust cloud with a distance of
its own. The rest of the picture is the **main nebula**, which is the
object at the center of the picture.

1. Click **From depth** in the **Masks** section of the tree. PSF Studio
   renders the picture and looks for depth planes, which takes about ten
   seconds. While it looks, the button reads **Stop finding**: click it to
   stop, and nothing is changed. PSF Studio then adds a mask of the
   nearest plane and shows it beside the picture. If the plane would be
   outside the two panes, the view changes to show the whole picture. The
   status line shows how many planes it found and the distance of the
   main nebula.
2. Under **1 · Depth planes**, click each plane the mask should cover.
   Each plane shows its distance in parsecs and light-years, and whether
   it is in front of the main nebula or behind it. Click a plane again to
   leave it out.
3. Set **Size** and **Soft edge** as for a
   [mask of a catalog object](#make-a-mask-of-a-galaxy-nebula-or-cluster).
4. Select a layer or an adjustment and choose the mask under **Mask**.

To stretch a plane on its own, give it a second stretch behind this mask:
see [Give a bright core a second stretch](#give-a-bright-core-a-second-stretch).
The steps are the same for a faint cloud as for a bright core.

When nothing in the picture lies at a distance of its own, PSF Studio
adds no mask and the status line explains that every nebula and cloud
it found belongs to the main nebula.

#### Where the distances come from

Seiza finds the planes, not PSF Studio:

- A catalogued nebula takes the distance the object catalog has for it,
  when that distance was measured or comes from an object the nebula
  belongs to. It becomes a plane when it is at least 15% nearer or
  farther than the main nebula.
- A dust cloud is placed by the stars: Gaia measured the distance of
  many stars in the picture, and a cloud hides the stars behind it. The
  distance at which the stars become scarce is the cloud's distance.

The distances do not come from how bright or how red anything looks. A
plane's shape is approximate: a nebula takes its catalog outline or an
ellipse, and a cloud the area where stars are missing. Where the mask
does not fit, paint on it.

The planes are saved with the picture. Click **Find again** under
**1 · Depth planes** to look again after the picture has changed. A mask
you made earlier keeps its shape.

Finding depth planes needs a plate solution and three catalogs: the
**Object catalog**, **Object distances** and **Star distances**. Install
them under **Catalogs and models** in
[Settings](#install-catalogs-and-models); the star distances come with the
[Gaia DR4 catalogs](#choose-a-smaller-or-a-bigger-set-of-gaia-dr4-catalogs).
Without **Star distances** PSF
Studio finds no dust clouds; without **Object distances** it finds no
nebulae at distances of their own. PSF Studio does not ask the Gaia
archive online.

## Choose what the picture keeps

Stacks rarely cover exactly the same pixels, so a picture has edges that
some stack does not reach. Select **Final picture** and choose under
**Crop**:

| Choice | The picture keeps |
|---|---|
| **Auto** | The largest rectangle that every stack covers. The picture has no empty edge. A new picture starts with this crop. |
| **Trimmed** | The smallest rectangle that holds every pixel all the stacks cover. Only rows and columns with no such pixel are removed. |
| **Whole** | Every pixel. |
| **Drawn** | The frame you commit with the Crop tool. See [Crop and rotate a picture](#crop-and-rotate-a-picture). |

Choose **Auto** for a clean rectangle. Choose **Trimmed** to keep everything
the stacks share when their edges are not straight, as in a mosaic: the
picture keeps its ragged edge, and a pixel that a stack does not reach is
drawn as [A color's stacks are drawn together](#a-colors-stacks-are-drawn-together)
describes, which is black for a picture of one color.

- The stretches and the histogram are measured over what the picture keeps.
- **Trimmed** and **Whole** show the picture upright. A picture with either
  takes the **Auto** crop when you turn it.
- A picture prepared before PSF Studio recorded the trimmed crop has it
  measured from the stacks when you first choose **Trimmed**. A large
  mosaic takes about a second, and the picture shows every pixel until
  then. The status line shows the size found.

## Crop and rotate a picture

To turn the picture a quarter turn or upside down without cropping it,
see [Turn a picture by 90°](#turn-a-picture-by-90). To crop it or rotate it
by any other angle, use the Crop tool.

The Crop tool shows the whole picture with a frame over it. The picture is
cropped only when you commit the frame.

1. Click **Crop** in the tool strip at the canvas's left edge. The canvas
   shows the whole picture, dimmed outside the frame. The frame starts as
   the picture's current crop, so you can also widen a crop you set before.
2. Set the frame:
   - Drag a corner or a side to resize it.
   - Drag inside it to move it.
   - Drag outside it to rotate the picture under it.
3. Press Return or click **Commit crop**. Studio crops the picture, as one
   edit that Undo takes back, and puts the tool down so the canvas shows the
   cropped picture. Press Escape or click **Cancel crop** to leave the
   picture's crop as it was.

If you choose another tool before committing, Studio commits the crop and
confirms this in the status line. Undo restores the previous crop.

The bar above the canvas has the tool's settings:

- **Ratio** keeps the frame to a shape while you resize it: **Free**,
  **Original** (the picture's own shape), **1:1**, **4:5**, **5:4**,
  **3:2**, **2:3**, **4:3**, **3:4**, **16:9**, **9:16** or **Custom**.
  Choosing a ratio fits the frame to it about its center. With **Custom**,
  click either number beside the menu, type a value and press Return.
- **Swap** changes the ratio's width and height, so 3:2 becomes 2:3. With
  **Free**, the frame's own width and height change.
- **Guides** draws lines inside the frame to compose the picture by:
  **None**, **Rule of thirds**, **Grid**, **Diagonals**, **Golden ratio**,
  **Golden spiral** or **Center cross**. With **Golden spiral**, click
  **Flip spiral** to turn the spiral to the next of its eight orientations.
  Guides follow the frame. They are not part of the picture, and no export
  has them.
- **Angle** turns the picture under the frame, from -45° to 45° clockwise.
  Drag the slider, or click the number, type an angle and press Return.
  **90° left** and **90° right** turn the picture a quarter turn. **Reset
  angle** straightens the picture and undoes any quarter turns.

The frame always stays inside the part of the picture every input covers.
When you rotate the picture, Studio makes the frame smaller where the
turned picture would not fill it, and gives the size back when you rotate
the other way.

The canvas and an export show the rotated crop. A picture rotated by
quarter turns keeps its pixels as they are. At any other angle, each pixel
is interpolated from the pixels around it:

- **An export** is resampled with Lanczos-3, which keeps fine detail and
  small stars close to how they were before the rotation. Studio limits
  each pixel to the range of the pixels it was interpolated from, so a
  bright star gets no dark ring.
- **The canvas** is a preview. It interpolates each pixel from the four
  around it, which is faster and slightly softer than the export. To judge
  sharpness, look at an exported file.

What a rotated crop does not change:

- Masks, heals and protected regions stay on the sky they were painted on.
  Studio keeps them in the uncropped picture's pixels and rotates them with
  it. You can paint and heal on a rotated picture.
- **Open in external editor** still writes the whole frame, upright and
  without the crop, so the layer it adds lines up with the picture.

What a rotated crop limits:

- **Add › Layer › From a file…** takes only a file of the picture's whole
  size while the crop is rotated. Studio refuses a file of the rotated
  crop's size, such as an export of the picture, because it cannot place a
  rotated file. The message shows the sizes.
- The picture's preview on a PSF Guard server shows the largest upright
  part of the rotated crop, not rotated. The histogram and the stretches
  that Seiza resolves from the picture are measured from that same part.

### Turn a picture by 90°

A stack opens the way its frames were captured, so a picture can open on
its side or upside down. To turn it, click **Turn 90° left** or **Turn 90°
right** in the top bar, beside the zoom buttons. Click twice for 180°.

Each click is one edit, which Undo takes back. The canvas and every export
show the turned picture. The turn keeps the part of the picture the crop
shows and resamples no pixel. Masks, heals and protected regions turn with
the picture.

A turn of 90° gives up one row or one column of pixels when the picture's
width and height are not both even or both odd, so that each turned pixel
is one pixel of the picture. A picture with the **Auto** crop has the row
or column back when you turn it again, and is on **Auto** when it is
upright. A picture set to **Trimmed** or **Whole** takes the **Auto** crop
when you turn it.

Under **Crop** in the Final picture's panel, **Auto** keeps the turn: on
a turned picture it removes a crop you drew and leaves the picture turned.
**Trimmed** and **Whole** show the picture upright.

While the Crop tool is in hand, the same buttons turn the frame being set,
and the turn is written when you commit the crop.

## Add a layer from an image file

A layer can show an image file: a picture you retouched in another app, or
any TIFF, PNG, FITS or XISF file.

1. In the layers list, click **Layer** in the **Add** row, then **From a
   file…**.
2. Choose the file. It must be the size of the picture's whole frame, or of
   its crop, as an export is. Studio refuses any other size and shows the
   file's size and the picture's.

Studio adds the layer on top of every layer. Set its opacity and blend,
mask it, add adjustments to it, hide it or remove it like any layer.

The picture keeps its own copy of the file, so you can move or delete the
file you chose. While that file is still there, the layer follows it: save
the file again in another app and the layer shows the new content within a
few seconds.

Studio reads the file's values as display values in the picture's working
space, Rec. 2020 on the sRGB curve. A 32-bit float file may hold values
above 1 for an HDR picture. Studio does not read a color profile from the
file, so a file in another color space shows the wrong colors. A TIFF
exported from Studio is in the working space.

## Pick a layer's color

1. Select a layer and click **Pick color** under **Color**.
2. Drag in the field: hue across, saturation up. The layer's color changes
   on the canvas as you drag.
3. Click **Done**, click outside the picker or press Escape.

The picker and the **Hue** slider under **Color** show the hue to a tenth
of a degree, such as 27.4°. To set an exact hue, click the number on the
**Hue** slider, type it and press Return. A drag with Shift held moves the
slider a tenth as far as the pointer.

When **Picker** is set to **Color space** and the picture's **Color
space** is Display P3, a red at full saturation can show a hue up to one
degree from the hue you typed. Display P3's purest reds are a little
outside Rec. 2020, so Studio keeps the nearest color Rec. 2020 holds.

Studio keeps layer colors in Rec. 2020, which holds more saturated colors
than most screens and files. The picker's field covers the colors inside
the picture's **Color space**, which **Export** sets for every format. A
layer whose color is outside it, such as a red layer of Rec. 2020's pure
red, keeps that color until you drag in the field. To pick from all of
Rec. 2020, see [Choose the colors Studio offers](#choose-the-colors-studio-offers).
The picker shows where the colors stop:

- With **Picker** set to **Rec. 2020**, hatched cells are out of gamut:
  outside the picture's **Color space**.
- A dotted line marks the edge of your screen's gamut when the screen
  shows fewer colors than the **Color space**.
- The **Output** and **Screen** lines say whether the layer's color is in
  gamut. The **Pick color** button shows **Out of gamut** or
  **Off screen** beside it.

A color out of gamut is not an error. The canvas and every export bring
each finished pixel into gamut: they lower the pixel's saturation toward
the gray of its own brightness until the screen or file holds it, which
keeps its brightness and roughly its hue. A layer's color is only one part
of each pixel, so a saturated layer color often leaves every pixel of the
picture in gamut.

**Fit output** and **Fit screen** lower the layer's color to the
saturation that the output or screen shows it at. The canvas can still
change a little, for two reasons:

- A pixel that mixes several layers was in gamut with the full color, and
  now gets the paler one.
- A layer's color multiplies the stretched brightness, so a faint pixel
  is not a dimmer copy of a bright one. A paler color shifts more in faint
  parts than the pixel-by-pixel mapping did.

On a sample narrowband picture, with the red layer shown alone, the canvas
changed by at most 8 of 255 levels after **Fit output**; with the green and
blue layers shown too, by up to 107.

### Choose the colors Studio offers

Open **Settings** and find **Colors**. Each choice is **Color space**,
the picture's export **Color space**, or **Rec. 2020**:

- **New RGB** sets the primaries that new red, green and blue layers get,
  from a recipe or **Add to this picture**. **Rec. 2020**, the default,
  gives each layer Rec. 2020's pure primary. Studio adds the layers up in
  Rec. 2020, so red, green and blue keep their full saturation, and a pixel
  outside the **Color space** is brought into it when the canvas or an
  export shows it. **Color space** gives that space's primaries instead,
  scaled so the three add up to white. Every layer color stays inside the
  **Color space**, but the primaries overlap when Studio adds them up in
  Rec. 2020, so the picture looks less saturated. Layers you already have
  keep their colors.
- **Picker** sets the colors the picker's field covers. **Color space**,
  the default, covers only the colors inside the picture's **Color
  space**. **Rec. 2020** covers all of Rec. 2020 and hatches the colors
  outside the **Color space**.

Studio keeps both choices for every picture on this computer.

### Show the colors out of gamut

Click **Gamut** in the top bar or press Shift-G. The canvas turns gray
and marks each pixel whose color is out of gamut:

- Green: outside the picture's **Color space**. An export shows the
  pixel less saturated.
- Yellow: inside the **Color space** but outside your screen's gamut. The
  canvas shows the pixel less saturated, but an export keeps it.

**Clipping** and **HDR range** turn **Gamut** off, and **Gamut** turns them
off.

### Show the signal to noise

Signal to noise tells you where a stack has real light and where it has
only noise. Use it to decide where a stretch can be stronger, where noise
reduction is needed, and whether a target needs more exposure.

Click **Signal to noise** in the top bar or press Shift-N. The canvas
colors the picture by the signal to noise of one stack:

| Signal to noise | Color | What it means |
|---|---|---|
| Under 1 | Dark | The pixel cannot be told from noise |
| About 3 | Blue | Faint, but real |
| About 10 | Teal | Clear, and can take strong contrast |
| 30 and more | Green to yellow | Bright, with little noise to see |

In the panel at the bottom left of the canvas, choose the stack and how
strongly the colors cover the picture. The panel also shows how much of the
picture is above 3 and above 10, and the stack's sky and noise.

For each pixel, Studio subtracts the sky from the stack and divides by the
noise of the sky. It measures the stack before noise reduction and every
other step except background extraction, so the numbers show what you
captured. A bright pixel has more noise than the sky has, so its true
signal to noise is lower than the one shown. Zoomed out, each pixel on the
screen is the average of several, which has less noise.

The colors are never in an export. **Clipping**, **HDR range** and **Gamut**
turn **Signal to noise** off, and **Signal to noise** turns them off.

### Read a pixel's numbers

Click **Loupe** in the top bar or press L, then move the pointer over the
picture. The loupe shows the pixels under the pointer enlarged, with the
red, green and blue of the one in the middle.

The loupe also warns you about colors out of gamut:

- **Out of Display P3 by 8%**, in green: the pixel's color is 8% more
  saturated than the picture's **Color space** holds, so an export shows it
  less saturated. The warning shows the name of your **Color space**.
- **Out of screen by 8%**, in yellow: your screen shows the color less
  saturated. It appears only when the screen's color space is not the
  picture's.
- **Out of gamut** counts the pixels in the loupe that are outside the
  **Color space**. Each has a green edge. A yellow edge marks a pixel only
  your screen cannot show.

Click **Loupe numbers** beside it, or press Shift-L, to add:

- The pixel's hue and saturation.
- The pixel's color in CIE coordinates: the 1931 **x** and **y** with the
  luminance **Y**, then **L\***, **a\*** and **b\***. A neutral gray is at
  x 0.3127, y 0.3290, with a\* and b\* at 0. White is at Y 1 and L\* 100.
- **Pixel**, **Average** and **Spread**: the pixel's brightness, the average
  of the 11 by 11 pixels in the loupe, and how much they differ from it.
  Over plain sky, the spread is the noise you see.
- For each stack, its **Value** at the pixel, the pixel's **SNR** (signal
  to noise), and **Avg. SNR**, the average of the 11 by 11 pixels. The average is
  the steadier number where the signal is faint.

### Check the sky's color

The line under the histogram that begins with **Sky** shows the red, green
and blue of the darkest part of the picture, and whether it is neutral or
leans to a color. When nebulosity fills the picture there is no empty sky,
so its faintest part is measured instead, and may rightly have a color.

### Proof an export's colors

Proof shows the picture on the canvas in the colors an exported file will
have, before you export it.

1. Click **Proof** in the top bar, beside **View stretch**. A panel opens
   under the button.
2. Click **Off** next to **Proof** to turn it on. You can also press
   Shift-S, with the panel open or closed.
3. Choose a **Proof intent** and watch the canvas. This is the same choice
   as **Intent** under **Export**, so it changes the exported file too.

To proof another color space, select **Final picture** and choose a
**Color space** under **Export**. The button next to **Color space** in the
panel selects **Final picture** for you.

**Screen intent** changes only the canvas, with Proof on or off. It sets
how a color your screen cannot show is brought inside the screen's range.
Studio keeps the choice for every picture on this computer.

Both intents have the same two values:

- **Relative**, the default, keeps every color inside the range as it is
  and moves each color outside it to the edge. Colors outside the range
  that differed only in saturation can end up the same.
- **Perceptual** also reduces the saturation of colors near the edge, so
  differences between saturated colors stay visible.

Both keep each color's brightness and roughly its hue, and leave colors
well inside the range unchanged. A picture with no color near the edge
looks the same with either.

Proof shows only the colors your screen can show. A file in a wider color
space than the screen looks on the canvas as it would in another program on
the same screen.

## Export a picture

1. Select **Final picture** and click **Export…**. To export what another
   row shows, such as one input after a step, select the row and use its
   **Export** section.
2. Choose a name and a format. Studio renders the document from its store
   at full resolution and writes the file.

The save dialog opens in the folder you last exported to, for a picture and
for a workspace file alike. The first time, it opens in your Pictures
folder for a picture and in your Documents folder for a workspace.

To share a picture, choose **JPEG**. A picture that is not HDR is written
as an 8-bit JPEG.

To write a smaller copy, such as one to post on the web, choose a
**Size**: **4096 px**, **2560 px** or **1600 px**. The copy's long side is
that many pixels, and PSF Studio sharpens the copy a little. **Full**
writes every pixel. A picture that is already smaller than the size is
written as it is.

Every format is written in the picture's **Color space**:

- **Display P3**, the default, for most wide-gamut screens.
- **sRGB**, for apps and sites that ignore color profiles.
- **Adobe RGB**, for print.
- **Rec. 2020**, the full range, which few screens show.

Colors outside the space lose saturation but keep their brightness and
hue. **Intent** sets how: see [Proof an export's
colors](#proof-an-exports-colors), which also shows the result before you
export. **Intent** does not appear for **Rec. 2020**, which holds every
color of the picture. The picture keeps both choices, and a PSF Guard
server that exports the picture uses them too.

Studio keeps every color in Rec. 2020, wider than any display shows: the
layers' colors, the calibrated red, green and blue, and each step's
result. Colors lose saturation only when the canvas maps the picture to
your screen or an export maps it to the file's space. A picture saved by an
earlier release keeps its layers' colors, except that a red, green or blue
layer of pure red, green or blue takes Rec. 2020's, to match color
calibration. The picture is saved in the new form, and earlier releases
cannot open it after that.

Every file records its color space so other programs show its colors as
Studio does. A TIFF, PNG, or JPEG embeds its space's ICC profile. A FITS or
XISF file records the space in its `COLORSPC` keyword, since neither format
carries an ICC profile here. An AVIF is tagged Rec. 2020 with the PQ curve, as
HDR readers expect, and contains only the colors of the **Color space**.

For an HDR picture, choose under **JPEG**:

- **Gain map** writes an SDR rendition and a gain map in one file.
  Any program shows the SDR rendition. A program that reads gain maps, on
  an HDR display, also shows the brightest areas above SDR white. macOS,
  iOS, Android and Chrome read these files.
- **SDR only** writes the SDR rendition alone. An HDR JPEG in Adobe RGB
  is always the SDR rendition alone, because a gain map's base is on the
  sRGB curve.

The SDR rendition is the picture as it is up to four fifths of SDR white.
Brighter areas are compressed beneath white, and each pixel keeps its hue.
To choose how the highlights are compressed yourself, add an **HDR to SDR**
step and export the picture with HDR turned off.

You can export as soon as a picture is open: an export does not wait for
the canvas and does not depend on which row is selected. When the picture
lacks something the document asks for, the line under the button lists it,
as in “Exported M 27.tif, without Noise reduction (not run).” Click **Run
tools** and export again to get the full picture.

An automatic **Output stretch** and **Texture** are measured over the whole
picture for an export. While you edit, the canvas measures 64 patches of
the picture, which is faster. About a second after you stop, Studio
measures the whole picture in the background and redraws the canvas with
its values when they differ visibly from the patches', so the canvas can
shift slightly once.

## Make a fly-through video

PSF Studio can turn a finished picture into a video in which the camera
flies toward the nebula. The stars pass by at their measured distances,
and a dust cloud in front of the nebula moves across it. You choose where
the camera stops, and PSF Studio works out the path between the stops.

The video needs four things:

- A layer of removed stars, so the stars can move apart from the nebula.
  A picture made with a recipe that removes stars has one.
- A plate solution.
- The **Object catalog**, **Object distances** and **Star distances**
  catalogs. Install them under **Catalogs and models** in
  [Settings](#install-catalogs-and-models); the star distances come with
  the [Gaia DR4 catalogs](#choose-a-smaller-or-a-bigger-set-of-gaia-dr4-catalogs).
  When one is not installed,
  the video mode shows which, with an **Open Settings** button, and
  prepares the video when you close Settings.
- To save a video file on Linux, ffmpeg installed on the computer.
  Without ffmpeg, PSF Studio on Linux saves the frames as PNG files. On
  macOS and Windows a video file needs nothing installed; see
  [What writes the video file](#what-writes-the-video-file).

### Open the video

Click **Video** at the end of the top bar. PSF Studio draws the picture
with its stars and without them and places the stars and the clouds at
their distances. This takes about twenty seconds for a large picture. The
preview then shows the video's first frame, which is the picture as you
made it.

The video starts with two stops: **Whole picture**, and a second stop a
little way in. Click **Show the picture** to return to the picture. The
video is saved with the picture, and undo and redo work on it as on any
other edit.

When you change the picture's layers or steps, PSF Studio prepares the
video again the next time the video is open.

### Set the stops

A stop is a view the camera reaches and stays at. The **Stops** list
shows each stop with the time the camera arrives and leaves. Click a stop
to see its frame and its settings.

- **Add** adds a copy of the selected stop after it. **Remove** removes
  the stop; a video keeps at least two. **Earlier** and **Later** move it.
- **Title** is the stop's name in the list and on the timeline. It is
  drawn on the video when **Titles** is on.
- **Fly in %** is how far the camera has flown toward the main nebula:
  0 is the picture as taken, and 95 is the farthest.
- **Zoom ×** enlarges the view without moving the camera.
- **Turn °** rotates the view.
- **Travel s** is how long the camera takes to arrive from the stop
  before. **Stay s** is how long the camera stays.
- **Looks at** is the point the camera faces. Click **Pick in the
  preview**, then click the point in the preview. **Middle** returns to
  the middle of the picture. When the picture has
  [depth planes](#make-a-mask-of-a-cloud-in-front-of-the-nebula-or-behind-it),
  a button for each plane points the camera at that plane, at the plane's
  own distance.

PSF Studio keeps every frame inside the picture. When a stop would show
the picture's edge, PSF Studio zooms in or flies less far and lists what
it changed under **About the camera's path**.

### Change the stops on the timeline

Each block on the timeline is the time the camera stays at a stop. The
gap before a block is the time the camera takes to reach the stop.

- Click a block or its name to select the stop.
- Drag a block or its name left or right to change the stop's place
  among the others. The stop changes places with the next stop once the
  pointer passes the middle of that stop's block.
- Drag a block's left edge to set **Travel s**, the time the camera
  takes to reach the stop. The first stop has no left edge to drag: the
  video starts there.
- Drag a block's right edge to set **Stay s**, the time the camera stays.

A dragged edge sets the time in tenths of a second, within the slider's
range. The timeline keeps its scale while you drag, so the edge stays
under the pointer; a video that gets longer runs past the end of the
timeline until you release. One drag is one edit: Undo takes it back.

### Plan a tour

Click **Plan a tour** to replace the stops with a tour of the catalog's
objects on the picture. The tour starts at the whole picture, stops at
each object and returns. Each stop takes its object's name as its title,
and **Titles** is turned on. PSF Studio asks before it replaces stops you
set. Undo brings the stops back.

### Play the video

- **Play** plays the video in the preview from the frame shown. Space
  plays and pauses.
- **Start** shows the first frame. **‹** and **›** move one frame; hold
  Shift to move ten. Left and Right do the same.
- Click or drag between the blocks of the timeline to move through the
  video. A click on a block selects its stop and shows the frame in which
  the camera reaches it.

The preview is drawn smaller than the video and shows the same frame.
It plays at the video's frames a second. If your computer cannot draw
the frames that fast, the preview shows every second or third frame at
an even pace. The exported video always has every frame.

### Choose the video's settings

- **Frame** is the video's size: **1080p**, **4K**, **Square**,
  **Upright**, or **The picture's shape**.
- **Frames a second** is 24, 30, 50 or 60.
- **Loop** makes the last frame lead back to the first, for a video that
  repeats.
- **Titles** draws each stop's title while the camera is there.
- **Object names** outlines and names the catalog's objects.
- **Fine detail** holds fine detail steadier as the camera moves. The
  export takes longer.
- **Watermark** is a line of text in the corner of every frame.

### Export the video

1. Choose **H.264** or **HEVC**. H.264 plays everywhere. HEVC makes a
   smaller file and takes longer. For an HDR picture you can also choose
   **HDR**; see [Export an HDR video](#export-an-hdr-video).
2. Click **Export video…** and choose a name. The name's ending decides
   the kind of file; see
   [What writes the video file](#what-writes-the-video-file).

PSF Studio shows the frame it is writing. Click **Stop** to stop; no
video file is kept. A 46-second 1080p video took about 40 seconds to
write through ffmpeg on an Apple M-series laptop; the computer's own
encoder is faster.

**Export frames…** saves every frame as a numbered PNG file. Choose a
folder, and PSF Studio writes the frames into a folder inside it named
for the picture. Frames from an earlier export in that folder are
replaced. A video editor opens the folder as an image sequence. Use this
to encode the video yourself, or on Linux when ffmpeg is not installed.
If you click **Stop**, the frames already written stay in the folder.

A **4K** video needs more of the picture than the preview does, so PSF
Studio prepares the picture again at a larger size before it writes.

### What writes the video file

PSF Studio writes a video file with the encoder that macOS or Windows
has built in, or through ffmpeg.

- On macOS and Windows, PSF Studio uses the computer's own encoder. On
  macOS the video's name can end in `.mp4`, `.m4v` or `.mov`. On Windows
  it can end in `.mp4` or `.m4v`.
- When the computer's own encoder cannot write a video and ffmpeg is
  installed, PSF Studio uses ffmpeg for that video. This happens for a
  name that ends in `.mkv`, and on a Windows computer that has no encoder
  for the format you chose.
- On Linux a video file needs ffmpeg. Through ffmpeg the name can end in
  `.mp4`, `.mov` or `.mkv`.

When PSF Studio has saved the video, it shows which encoder wrote it.

When the computer has both, the export panel shows **Encoder** with
**macOS** (or **Windows**) and **ffmpeg**. Click one to use it for every
video; PSF Studio then does not switch to the other. Both write H.264,
HEVC and HDR videos with the same colors, and files of about the same
size. The computer's own encoder is faster: a 10-second 1080p video took
7 seconds to write on an Apple M-series laptop, and 10 seconds through
ffmpeg; the HDR video took 6 seconds, and 19 through ffmpeg.

On Windows, HEVC and HDR need an HEVC encoder on the computer, which
often comes with its graphics hardware. If the computer has none and
ffmpeg is not installed, PSF Studio shows a message and writes nothing;
choose **H.264** instead.

### Export an HDR video

An HDR picture has highlights brighter than white: star cores and bright
nebula. To make a picture HDR, turn on **HDR** in the top bar or under
**Final picture**. The video mode then offers **HDR** beside **H.264**
and **HEVC**.

- **HDR** saves an HDR10 video: HEVC with 10 bits a channel, in BT.2020
  colors on the PQ curve. White in the picture is written at 203 nits,
  and the highlights go above it, as far as the picture's headroom
  allows. An HDR screen shows the highlights brighter than white. Most
  players show the video on an SDR screen too, and darken or compress
  the highlights in their own way.
- **H.264** and **HEVC** save an SDR video of the same picture, in sRGB
  colors. The highlights above white are compressed to fit below white,
  as PSF Studio shows them on an SDR screen.
- **Export frames…** always saves SDR frames.

The preview shows an HDR picture's highlights brighter than white when
the canvas shows them: on an HDR display, with **HDR** on. The line under
the preview then ends in **HDR**. On an SDR display, or while the top bar
shows **Shown in SDR**, the preview compresses the highlights to fit
below white, as an SDR video has them. On Linux the preview is always
SDR. The preview does not depend on the format you choose.

The camera's path, the stops and the titles are the same in every
format; titles and the watermark are written at white, not brighter.

Through ffmpeg, an HDR video needs an ffmpeg whose libx265 encoder
writes 10 bits. The ffmpeg that Homebrew installs does. If yours does
not, PSF Studio shows a message and writes nothing. This applies when
ffmpeg writes the video: on Linux, or when you chose **ffmpeg** under
**Encoder**.

### What the video does not do yet

- A picture without a layer of removed stars cannot be made into a
  video.
- A picture cropped at an angle is filmed from the largest upright
  rectangle inside the crop.
- Exported frames are SDR. Only an HDR video file keeps the highlights
  above white.
- The video has no sound.

## Make a video of the processing steps

PSF Studio can make a video that shows how a picture was processed. The
video starts with the stacked picture, shows the picture after each step
in the order the steps run, and ends with the finished picture. A step
that edits one input or one layer is shown on that input or layer, as the
canvas shows it while you edit the step. You can add titles, and move the
view closer to show what a step changed.

This video needs no catalogs, no plate solution and no layer of removed
stars. On Linux, saving a video file needs ffmpeg installed on the
computer; see [What writes the video file](#what-writes-the-video-file).

### Open the steps video

1. Click **Video** at the end of the top bar.
2. Click **Steps** at the top of the panel. **Fly-through** shows the
   [fly-through video](#make-a-fly-through-video) again.

PSF Studio draws one picture for each key frame. This takes a few seconds
for each key frame of a large picture: 28 seconds for a picture of 12
steps on an Apple M-series laptop. The preview then shows the video's
first frame, which is the stacked picture.

The stacked picture and the pictures of the early steps are still linear,
so they would look black. PSF Studio shows them with the same automatic
stretch that the canvas uses before you add a stretch. A channel that a
step has stretched is shown as the step left it.

The video starts with one key frame for the stacked picture, one for
each step that is on, and one for the finished picture. Steps of the same
name that run one after another on the same thing share one key frame.
A picture with more than 14 such key frames starts with its steps
grouped into edits; see
[Group the steps into fewer key frames](#group-the-steps-into-fewer-key-frames).
The video is saved with the picture, and undo and redo work on it as on
any other edit.

PSF Studio plans two kinds of key frame differently, because the whole
picture would not show what their steps change:

- A key frame of deconvolution, sharpening or noise reduction alone
  magnifies the middle of the picture 4 times. The video shows the
  magnified picture before the step, then with the step, and takes one
  and a half seconds to move there and back. Choose where it looks with
  **Centers**; see [Set the key frames](#set-the-key-frames).
- A key frame of color calibration or linear fit alone, before the
  inputs are stretched, stays for 0.8 seconds and shows no picture before
  the step. The automatic stretch draws each input from its own
  background and range, so the picture looks the same with the step and
  without it. What the step changed shows from the stretch on.

Every key frame is yours to change after that.

### How the measured change fits the key frames

When the pictures are drawn, PSF Studio compares each key frame's picture
with the picture before its steps. The **Picture change** reading in the
key frame's settings shows the result: how far the picture's red, green and
blue move, as an average over the picture, in percent of white. The two
pictures are compared in the key frame's view, so a step of one input is
measured on that input.

PSF Studio then fits the key frames that are still as it planned them:

- A magnified key frame centers the part of the picture that its steps
  change most, in place of the middle. The part is as large as the frame
  shows at the key frame's zoom. One star that changes a lot counts no
  more than a few pixels of nebula, so the frame shows changed detail and
  not a single star. When no part changes clearly more than the middle,
  the key frame stays on the middle.
- A key frame whose steps change the picture by less than 0.1% stays for
  0.8 seconds and shows no picture before the steps. **Picture change**
  shows **little** beside the number. A magnified key frame is planned to show
  small detail, so it is shortened only when its steps change nothing.

A key frame that you have changed keeps your settings. When you change
any key frame, PSF Studio saves the video as the panel shows it, with
the fitted key frames.

### What a key frame shows

A key frame follows what its step edits:

- A step of one input, such as the stretch of Ha, shows that input in
  gray, up to that step. This is what the canvas shows when you select
  the step under its input.
- An edit that belongs to one layer shows that layer alone.
- **Star stretch** shows the stars alone in color when a layer group
  combines the same RGB star inputs. Set **Before s** above zero to
  compare the unstretched stars with the stretched stars. If no group
  matches, Studio shows the whole picture.
- Other steps on a group of inputs, on every input or on the whole picture
  show the whole picture up to that step. So do the stacked picture and
  the finished picture.

To show the whole picture at a step of one input or one layer, select
the key frame and choose **Whole picture** under **View**. **What the
step edits** follows the step again. PSF Studio draws the picture the
first time a key frame needs it.

### Show a mask and its effect

When Studio plans a **Steps** video, it adds a key frame for the mask
before the edit if there is room. White selects the full effect, black
protects the picture and gray applies part of the change. Studio can show
painted and shared layer masks, clipping and brightness masks on
adjustment layers.

For example, add **Saturation** to the Iris Nebula and choose **Mask by
brightness**. Studio reads the brightness of the picture beneath the
adjustment. The Iris video uses **From** 0.000, **To** 0.035 and
**Softness** 0.085. The darkest sky receives the full saturation change.
The effect fades to zero at 0.120, leaving the bright core in color.
The video lists those values when settings are on.

To add a mask to a saved video, select the adjustment under **Video →
Steps** and click **Add**. Select the first of the two key frames and
turn on **Show mask**. On the second, leave **Show mask** off and set
**Before s** above zero. Keep the same zoom and center on both frames
so viewers can compare the mask, the original picture and the result.

### Compare calibration and background extraction

In **Video → Steps**, select **Stacked** and choose **New picture defaults**
to see how Studio combines these channels in a new picture. Choose
**Current layer colors** to show the stacks with your layer colors instead.
Both views use the prepared stacks.

Select a **Color calibration** or **Background extraction** key frame and
choose **Show difference**. If the steps are grouped, plan the video with
individual steps first. Studio draws the card in the preview and the export.
It uses one stretch for both views. The third panel shows the absolute
change in each channel at six times its display strength.

Calibration compares a central sample of the first RGB set. Studio uses
isolated stars when available. For older pictures, run the tools again
to record the samples. Background extraction compares H-alpha when available, or the first affected
channel at zero strength and at your chosen strength. The card identifies
the channel. A comparison needs a measured correction.

### See a step's picture before and after

A key frame can show the picture before its step first. The video
arrives at the picture as it was before the step, in the same view,
stays for the seconds **Before s** gives, and changes to the picture with
the step over one second without moving. For the stretch of Ha, the video
shows Ha before the stretch, then Ha stretched. While the picture before
the step shows, the title ends in **· before**.

Before a stretch, the video shows the input as it is, without the
automatic stretch: nearly black, with only the brightest stars. The video
then goes from the unstretched input to the stretched one. This applies
when the key frame's steps stretch every input that its picture shows
unstretched. When the steps leave one of those inputs unstretched, the
picture before them keeps the automatic stretch.

PSF Studio plans a key frame with one second of **Before s** when the
key frame before it shows something else, such as another input. When
the key frame before it already shows the picture before the step, at the
same zoom, Studio usually sets **Before s** to 0. When several slider
changes share one key frame, Studio keeps the pause so you can see
their starting positions.

Set **Before s** to 0 to leave the picture before the step out, or to
more seconds to show it for longer. The stacked picture and the finished
picture have no **Before s**.

### See a step's settings and each change to them

The video lists the settings of a key frame's step above the title, each
with its value. A slider also has a small track with a mark where the
value lies in the slider's range.

Set **Before s** above zero to show the starting values before the picture
changes. As the picture fades or wipes to the result, the slider marks and
numbers move to your saved values. When **Each changed setting** is off,
the sliders move together. When it’s on, earlier changes stay in place
while the next slider moves.

**Step settings**, under **Video**, chooses which settings are listed:

- **Changed** lists the settings whose value differs from the value a new
  step of that kind starts with. A step you left as it was added lists
  nothing.
- **All** lists every setting the step's panel shows, up to six lines. When
  a step has more, the changed settings are kept.
- **Off** lists nothing.

A step you changed gets one key frame of the step as it was added, then
one more for each changed setting, in the order the step's panel lists
them. As the video comes to a setting's key frame, the picture changes
and the setting's value moves from its starting value to yours. The line
that is changing is drawn in light blue. A setting that a later key frame
changes shows its starting value until then. Each of these key frames is
titled with the step and the setting, such as **Stretch · Ha · Sky
floor**.

PSF Studio plans these key frames for the steps it can redraw at once:
stretches, the star stretch, curves and the other steps of layers and of
the whole picture. A step before the stretch, such as background
extraction, lists its changed settings but has one key frame, because
its result is prepared into the picture. A tool's step lists the settings
the tool was given.

PSF Studio compares a step with a new step of its kind, not with your
edit history. A setting you changed and then set back is not listed, and
a recipe's own choices are listed when they differ from a new step's.

Turn **Each changed setting** off, under **Plan**, to give every step one
key frame. The settings are still listed while **Step settings** is not
**Off**.

To show a step with only some of its changes on a key frame of your own,
select the key frame and click **Setting before** or **Setting after**.
**Settings** shows how many of the changes the key frame's picture has.

### Group the steps into fewer key frames

A picture with many steps makes a long video. Under **Plan**, **Key
frames** chooses what each key frame shows:

- **Each step** gives every step that is on a key frame.
- **Edits** gives one key frame to an input's steps before its stretch,
  one to its stretch, and one to its steps after the stretch. Each
  layer's edits share one key frame. Steps on several inputs or on the
  whole picture share one while they run one after another in the same
  part of the processing.
- **Inputs and layers** gives each input one key frame for all of its
  steps, and each layer one.

A key frame of several steps is titled with what the steps apply to and
their names, such as **Ha · Background extraction, Deconvolution**. It
shows the picture after the last of its steps, and its **Before s** shows
the picture before the first.

A choice plans the key frames again, as **Plan from the steps** does, and
so does **Each changed setting**. PSF Studio asks before it replaces key
frames you changed.

### Set the key frames

A key frame shows the picture up to one step, in one view. The **Key
frames** list shows each key frame with the time the video arrives and
leaves. Click a key frame to see its frame and its settings.

- **Add** adds a copy of the selected key frame after it. **Remove**
  removes the key frame; a video keeps at least one. **Earlier** and
  **Later** move it.
- **Shows** is the step the picture is shown up to. **Step before** and
  **Step after** choose another step.
- **View** appears for a step of one input or one layer; see
  [What a key frame shows](#what-a-key-frame-shows). **Follows** is the
  input or the layer the key frame shows.
- **Title** is drawn on the video while the video is at the key frame,
  when **Titles** is on. A key frame without a title of its own is titled
  with its step's name.
- **Zoom ×** magnifies the view. At 1 the whole picture shows. PSF Studio
  draws a picture larger when a key frame magnifies it more than twice,
  so the view shows the picture's own pixels. The saved video does this
  at any zoom. The preview draws the larger picture the next time it
  prepares the video, so right after you raise **Zoom ×** the preview can
  look softer than the saved video.
- **Travel s** is how long the video takes to arrive from the key frame
  before. The picture changes and the view moves during this time.
  **Stay s** is how long the video stays.
- **Before s** is how long the video first shows the picture before the
  step; see
  [See a step's picture before and after](#see-a-steps-picture-before-and-after).
- **Centers** is the place in the middle of a magnified view. Click
  **Pick in the preview**, then click the place in the preview.
  **Middle** returns to the middle of the picture.

To look closer at what a step changed, select the step's key frame, click
**Add**, and give the copy a zoom and a place. Both key frames show the
same step, so the picture stays the same and only the view moves.

When you add or remove steps, click **Plan from the steps** to replace
the key frames with newly planned ones for the steps as they are now,
grouped as **Key frames** says. PSF Studio
asks before it replaces key frames you changed. Undo brings them back. A
key frame whose step was removed shows the finished picture.

On the timeline, each block is the time the video stays at a key frame,
with the time it shows the picture before the step. Drag a block or its
name to change the key frame's place, a block's left edge to set
**Travel s**, and its right edge to set **Stay s**, as in
[Change the stops on the timeline](#change-the-stops-on-the-timeline).

### Choose the steps video's settings

- **Frame** and **Frames a second** are the same as for the
  [fly-through video](#choose-the-videos-settings).
- **Change** is how one step's picture becomes the next. **Fade** lets
  the next picture come in over the one before. **Wipe** moves a line
  across the picture from the left, with the next picture behind it.
- **Titles** draws each key frame's title.
- **Step settings** lists the settings of each key frame's step above
  the title; see
  [See a step's settings and each change to them](#see-a-steps-settings-and-each-change-to-them).
- **Watermark** is a line of text in the corner of every frame.

Play the video as described in [Play the video](#play-the-video).

### Export the steps video

Export works as described in [Export the video](#export-the-video) and
[Export an HDR video](#export-an-hdr-video). PSF Studio draws each
picture again at the video's size when the video reaches it, and shows
the name of the picture it is drawing.

In an HDR video, the finished picture and every step's picture keep
their highlights brighter than white.

### What the steps video does not do yet

- The whole picture at a step is the picture with every later step
  turned off. A layer's blend, opacity and masks are the same in every
  picture.
- A key frame cannot show an input of your choice at a step of another
  input.
- The picture before a step changes to the picture with it in one
  second. That time cannot be set.
- The video shows steps in the order they run, which can differ from the
  order in the layer list.
- A step before the stretch and a tool's step have no key frame for each
  changed setting. A choice, such as the kind of a stretch, has none
  either: the step as it was added is shown with your choice.
- The settings are the ones the step has now. The video does not replay
  the edits you made on the way.
- The measured change is of the picture as the video draws it. A step
  before the stretch is drawn with the automatic stretch, which can hide
  what the step changed: see
  [Open the steps video](#open-the-steps-video).
- The video has no sound.

## Let an assistant plan a video

An assistant that drives PSF Studio can plan a video for you, for example
when you ask it for a tour of the picture's best detail. The assistant
has two tools for this. The Video panel has no controls for them.

### Where the picture's detail is

`studio_video_interest` lists the parts of the picture that are worth a
closer view:

- **Detail** is the parts of the picture with the most structure. PSF
  Studio measures how much the light changes from pixel to pixel on a
  small copy of the picture, so stars average into the sky and do not
  count. Each part is as large as a frame shows at the zoom the assistant
  asks for, and no two parts overlap. A part's score is 1 when it has the
  picture's average detail and 3 when it has three times that. For the
  fly-through video, the detail is measured on the picture without its
  stars. For the steps video, it is measured on the finished picture.
- **Objects** is the catalog's objects on the picture, with their
  positions and sizes. This needs a plate solve and the object catalog;
  see [Install catalogs and models](#install-catalogs-and-models).
- For one key frame of the steps video, the tool also lists the parts
  that the key frame's steps change most. PSF Studio centers a magnified
  key frame on the first of them when it changes clearly more than the
  middle of the picture; see
  [How the measured change fits the key frames](#how-the-measured-change-fits-the-key-frames).

The assistant sets a key frame's or a stop's **Centers** to a part's
position.

### A tour of chosen places

`studio_plan_video_tour` plans a fly-through tour of places the assistant
gives, in the same way that **Plan a tour** plans one of the catalog's
objects: from the whole picture to each place and back. The assistant
gives each place a position, a size and a title, and may set how long the
camera stays and how much it turns on the way. The camera visits the
places in a short round. The first three places stay half as long again.

A planned tour replaces the stops. Undo brings them back.

PSF Studio frames each place as a part of the main nebula. A place on a
cloud in front of the main nebula is framed a little wide.

## Edit a picture in another app

1. Select **Final picture**, or any row, and click **Open in external
   editor**. For a row other than Final picture, the button is in the row's
   **Export** section.
2. Studio writes the picture beside its document, adds a layer on top of
   every layer that shows the file, and opens the file. The file is the
   whole frame, without the crop.
3. Edit the file in that app and save it in the same format. The layer
   shows the edit.

### Choose the format and the app

Open **Settings** and go to **External editor**:

- **File format** sets how Studio writes the file:
  - **16-bit TIFF**, the default, opens in almost any editor, such as
    Photoshop or Affinity Photo. Values brighter than white are clipped.
  - **32-bit TIFF** keeps every value, for an HDR picture.
  - **XISF** is PixInsight's own format, as 32-bit floats.
  - **FITS** opens in most astronomy programs, as 32-bit floats.
- **Open with** sets the app that opens the file. Click **Choose app…** and
  select the app, such as PixInsight or Adobe Photoshop. On Windows and
  Linux, select the program's file. Click **Use default app** to go back to
  the app your system uses for the file's format.

Studio keeps both settings for the next start. The format applies to the
next file Studio writes. **Open in external editor** on a file layer opens
the layer's file in the chosen app and keeps the file's own format.

To go back to Studio's picture, hide or remove the layer. To edit the file
again, select the layer and click **Open in external editor**. The file
does not follow later changes to the layers beneath it: click **Open in
external editor** on Final picture again to edit the current picture, which
adds another file and another layer.

For a picture on a PSF Guard server, Studio saves each layer's file to the
project with the picture, and another computer downloads it when it opens
the picture.

## Keep a snapshot

A snapshot keeps the picture and its whole history as they are at one
moment. Undo and Redo follow one line of edits: when you go back and make a
new edit, the edits that were ahead are dropped. A snapshot keeps them.

1. In the left pane, scroll to **Snapshots**, above **History**.
2. Click **Take snapshot**, type a name and press Return. Press Return
   with nothing typed, or Esc, to keep the name Studio gives it:
   **Snapshot 1**, **Snapshot 2** and so on. You can take one wherever **History** stands, also after
   going back: the snapshot then holds the edits you undid as well.
3. To go back to a snapshot, click it. The picture and **History** become
   what they were when you took it, so you can still undo and redo from
   there.

Before Studio goes back to a snapshot, it keeps what is open as a snapshot
of its own, named **Before “…”**, unless a snapshot already holds exactly
that. Nothing is lost by going back.

To rename a snapshot, click its **Rename**, change the name and press
Return. To delete a snapshot, click its **×** and then **Delete**. A deleted
snapshot cannot be brought back. A picture keeps up to 100 snapshots; one
more replaces the oldest that Studio took itself.

Snapshots are kept beside the picture in `<picture>.snapshots.json`. A
picture saved to a PSF Guard server takes its snapshots with it at the next
save, and a workspace file contains them. A workspace file with snapshots
cannot be imported by a PSF Studio from before snapshots; one without them
can.

## See which edits an assistant made

When an assistant edits the picture through the
[MCP server](#drive-studio-from-an-assistant), a list of its edits opens
over the top right corner of the canvas, the latest first. The list also
shows when the assistant:

- used Undo or Redo, or took or went back to a snapshot;
- started a run of the tools, or stopped a run;
- exported the picture;
- chose light frames or stack files for a new picture, or started
  stacking them;
- updated the picture's stacks, or changed the folders the picture is
  stacked from;
- added a stack file to the picture, changed what a file holds, or
  prepared the picture again.

While **Picture setup**, the start page or the page of a stacking run covers the
canvas, the list is at the bottom right corner of that page. The list
stays when the picture is prepared again, and starts empty when another
picture opens.

- Click **Hide** to close the list. The next edit from the assistant opens
  it again.
- To open the list yourself, scroll to **History** in the left pane and
  click **Show MCP edits**.
- **History** marks each edit the assistant made with **MCP**. Your own
  edits have no mark. Undo and Redo treat both alike.

The list holds the latest 100 edits since the picture opened. **History**
keeps the marks with the picture, so they are there when you open it again.
Edits made before PSF Studio recorded who made them have no mark.

## Move a picture to another computer

A workspace file contains a whole picture: its document, its history, its
snapshots, the
files its file layers show and the channel stacks it was made from. It
needs no PSF Guard server.

- To write one, select **Final picture** and click **Export workspace…**.
  Studio writes one `.psfstudio` file. The stacks are copied into it, so
  the file is about as large as the stacks and the layers' files together.
- To open one, click **Open**, then **Import workspace…**, or click
  **Import workspace…** under **Final picture**. Studio checks every file
  in the workspace against its list, opens it as a new picture in its
  pictures folder, and prepares the picture from the stacks. Preparing runs
  the picture's tools again; a tool this computer does not have is left to
  run later.

A picture you stacked from light frames also brings its stacking record:
the folders it reads, your choices, and the record of its last run that
Picture setup shows. The workspace holds no light frame, no calibration frame and
no master, only the stacks. On the other computer, Picture setup shows how the
stacks were built. To update the stacks there, copy the frames to that
computer and
[change the folders the picture is stacked from](#change-the-folders-a-picture-is-stacked-from).
The first update there stacks every frame, because the masters and the
stacks' checkpoints stay on the computer that made them.

Studio refuses a workspace file that was changed or damaged and imports
nothing from it. An imported picture's file layers show the copies the
workspace brought and follow no file. A picture that was linked to a PSF
Guard server keeps its link and can be saved back to that server.

The format is described in
[The workspace file](../docs/design/psf-studio.md#the-workspace-file).

## Update a picture's stacks from the server

Opening a target from the **PSF Guard** panel downloads the stacks the
server built again. A picture you open from the list of recent pictures
opens as it is, without asking the server. Picture setup shows how such a
picture's stacks stand, and updates them.

1. Open the picture and click **Picture setup**. Under **Stacks from the PSF Guard
   server**, Picture setup lists each stack with who made it (PSF Guard or WBPP),
   its frames and its exposure. Studio asks the server for the target's
   stacks now, and **On the server** shows the result for each stack:
   - **Up to date**: the picture has the server's current stack.
   - **Built again**: the server has a newer stack of this channel.
   - **New**: the server has a stack the picture does not have.
   - **No longer listed**: the server no longer has this stack.
2. When the line under the table reports newer stacks, **Update stacks** is
   highlighted. Click it. Studio downloads only the stacks that changed and
   prepares the picture from them. Your layers, steps and masks are kept.

Picture setup asks the server when you open it, after each run, and when you click
**Check the server again**. When Studio is not connected to the server or
is signed out of it, the line explains that: click **PSF Guard**, connect,
then click **Check the server again**.

A warning appears when a stack built again is registered to another frame
or has another size. Masks, heals and the crop are in the old stacks'
pixels, so check them after the update.

When the target has stacks PSF Guard made and stacks WBPP made, **Opened
from** shows which the picture uses. Click the other to download its
stacks and prepare the picture from them. WBPP's stacks can have another
size than PSF Guard's, so check masks, heals and the crop afterwards.

## Open a newer version from the server

A picture on a PSF Guard server can be changed while it is open in Studio:
on its page in PSF Guard, or in Studio on another computer. When Studio's
window comes to the front, and every minute while it is there, Studio asks
the server for the picture's newest revision.

When the server has a newer revision, the top bar shows who saved it, such
as **Changed in PSF Guard by ana** or **Changed on Dome PC by ana**, with
**Open the newer version**. Studio does not replace the open picture.

- Click **Open the newer version** to open the server's revision. Edits
  made on this computer since the last save are discarded.
- If you keep editing instead, the server refuses Studio's next save.
  Studio keeps your edits on this computer and offers **Save as a copy**,
  which saves them as a new document.

## Install catalogs and models

PSF Studio calibrates colors against Gaia, plate solves a picture made
from stack files, and runs the Seiza noise model, the Seiza sharpen
model and the Seiza star removal model. Each needs files on your computer:

| Item | Needed for |
|---|---|
| Gaia DR4 catalogs | One install of Gaia photometry, the star catalog, the blind index and the star distances, in a smaller or a bigger size |
| Gaia photometry | Color calibration |
| Gaia spectra | Optional: predicting a star's color from its measured spectrum in color calibration |
| Star catalog | Plate solving a picture made from stack files, and fusing the stacks of several telescopes or several stack files of one channel |
| Blind index | Plate solving a stack file whose header does not record where it points |
| Object catalog | A mask of a galaxy, nebula or cluster, and protecting them from a background extraction |
| Star distances | Moving each star by its distance in a [fly-through video](#make-a-fly-through-video), and finding dust clouds in front of a nebula and behind it, for a [mask of a depth plane](#make-a-mask-of-a-cloud-in-front-of-the-nebula-or-behind-it) |
| Object distances | Finding nebulae nearer or farther than a picture's main nebula, for the same video and mask. It needs the Object catalog |
| Seiza noise model | The Seiza noise model tool, which reduces noise |
| Seiza sharpen model | The Seiza sharpen model tool, which sharpens stars and detail |
| Seiza star removal model | The Seiza star removal model tool, which removes the stars and keeps them as an image of their own |
| ONNX Runtime | Running the Seiza models |

Click the **Settings** button at the right of the top bar, or
**Settings…** on the start page. **Catalogs and models** shows each item,
whether it is installed, its path and its size.

- If PSF Studio is connected to a PSF Guard server on the same computer
  and the server has an item, Studio reads the server's file where it is.
  The row shows **Read from the PSF Guard server on this computer**. Studio
  keeps no copy, and you do not need to click anything.
- If a connected server on another computer has the item, click
  **Download from *server***. The row shows the size of the download.
- Otherwise click **Install**. Studio downloads the item from Seiza's
  public downloads, or for ONNX Runtime from its release, and verifies it.
  Gaia photometry, the star catalog, the blind index and the star
  distances come with the Gaia DR4 catalogs. The button in each of their
  rows is **Install Gaia DR3**, which installs that one catalog from
  Gaia DR3.

### Choose a smaller or a bigger set of Gaia DR4 catalogs

Gaia photometry, the star catalog, the blind index and the star distances
come from Gaia DR4 as one set. Seiza publishes the set in two sizes, and
the **Gaia DR4 catalogs** row installs either one:

| Button | Stars | Download |
|---|---|---|
| **Install smaller set** | To magnitude 13 | About 1.6 GB |
| **Install bigger set** | To magnitude 17 | About 17 GB |
| **Install stars to magnitude 20** | The star catalog alone, to magnitude 20 | About 12 GB |

Install the bigger set when you have the disk space and work with narrow
fields. A narrow field holds few stars brighter than magnitude 13. With
the smaller set, PSF Studio may not plate solve such a field, and color
calibration measures few stars. A fly-through video and a depth mask also
place more stars at measured distances with the bigger set.

With the smaller set you can still calibrate a narrow field against
fainter stars: the Color calibration step offers the sky cell of the open
picture, as the steps under **Check Gaia DR4** in this section describe.

PSF Studio installs the bigger set in three parts: the star catalog and
the blind index (about 3.7 GB), then the star distances (2 GB), then Gaia
photometry (11.6 GB). If you click **Stop**, the parts that finished stay
installed. The row then lists the parts that are missing and shows
**Install the rest**.

After you install the smaller set, the row shows **Install bigger set**.
When both sets are installed, PSF Studio reads the bigger set.

**Install stars to magnitude 20** adds the deepest Gaia DR4 star catalog
for the whole sky, with its blind index. PSF Studio plate solves with it
before the star catalog of either set. It holds no star colors and no
star distances, so install a set as well: color calibration and a
fly-through video read those from the set. The catalog is in the folder
`gaia-dr4-g20`.

PSF Studio reads a Gaia DR4 set before Gaia DR3 catalogs that are already
on the computer. The row of each catalog shows which file Studio reads,
such as **Gaia DR4 to magnitude 17** or **Gaia DR3 to magnitude 17**.

- If your Gaia DR3 star catalog reaches magnitude 17, the smaller set
  would give a plate solve fewer stars than you have now. The row lists
  **Install bigger set** first and explains this beside **Install smaller
  set**.
- Color calibration measures each picture against the installed Gaia
  catalog that gives it the faintest calibration stars. It keeps using
  Gaia DR3 photometry where that reaches fainter stars than the Gaia DR4
  set does.
- Gaia DR3 catalogs stay on the computer.

### Install a Gaia DR3 catalog

You can still install the Gaia DR3 catalogs, one at a time. While a
catalog is not installed, its row shows **Install Gaia DR3**:

| Row | Gaia DR3 catalog | Download |
|---|---|---|
| Gaia photometry | To magnitude 15 | About 480 MB |
| Star catalog | To magnitude 17 | About 1.5 GB |
| Blind index | For the star catalog | About 1.6 GB |
| Star distances | Stars to magnitude 16 | About 1 GB |

PSF Studio installs a Gaia DR3 catalog in the catalog folder and reads it
there until you install a Gaia DR4 set. A plate solve needs the star
catalog and the blind index from the same release, so install both.

With the smaller Gaia DR4 set, install Gaia DR3 photometry as well. Color
calibration measures stars three magnitudes brighter than a Gaia DR4
catalog's faintest star: to magnitude 10 with the smaller set, and to
magnitude 13 with Gaia DR3 photometry. The **Gaia photometry** row shows
**Install Gaia DR3** beside the smaller set for this reason, and then
shows both catalogs, as **Gaia DR4 to magnitude 13, and Gaia DR3 to
magnitude 15**. The bigger set's calibration stars reach magnitude 14, so
its row has no such button.

Each set is in a folder of its own inside the catalog folder: `gaia-dr4`
for the smaller set and `gaia-dr4-g17` for the bigger set. Seiza's own
tools install and read the sets there. To remove a set, close PSF Studio
and delete its folder. When `SEIZA_CATALOG_DIR` is set, the set is
installed in that folder itself, and only one set can be there.

The **Star distances** row shows what the file in use holds, such as
**Gaia DR4 stars to magnitude 17**. The video mode's panel shows how many
of the picture's stars Gaia measured: on one 4° picture, 26,669 stars with
the Gaia DR4 distances to magnitude 17, and 14,964 with the Gaia DR3
distances.

A row shows the download's progress and a **Stop** button. Stop removes
the partial download. If an install fails, the row shows the reason and
the buttons again. A download from a server that lost its connection
continues from the bytes it already has.

PSF Studio.app for a Mac with Apple silicon includes ONNX Runtime. Its row
shows **Installed** and **Inside PSF Studio**, and you install only the
models. Studio for Windows or Linux, and Studio you build yourself, uses the
ONNX Runtime you install here.

Studio installs catalogs in Seiza's catalog folder
(`~/Library/Application Support/fyi.Seiza.seiza/catalogs` on macOS, or
`SEIZA_CATALOG_DIR`) and the Seiza models and ONNX
Runtime in PSF Guard's noise model folder (`~/Library/Application Support/psf-guard/noise-model`
on macOS, or `PSF_GUARD_NOISE_MODEL_DIR`). PSF Guard on the same computer
reads both folders.

Studio calibrates a picture when it prepares the picture's store. After
you install a catalog, select an input and click **Run tools** to
calibrate the open picture. When a picture was not calibrated because a
catalog is missing, the Color calibration step shows an **Open Settings**
button.

Studio also calibrates against Gaia DR4 files in the catalog folder. They
give a picture with a narrow field several times as many stars to measure.
Seiza publishes Gaia DR4 one sky cell at a time. When the open picture has
a plate solve, lies inside one sky cell and was not measured against Gaia
DR4, the Color calibration step offers that sky cell under its calibration
note:

1. Click **Check Gaia DR4**. Studio reads which files Seiza publishes for
   the picture's sky cell. Nothing is read from Seiza before this click.
2. Click **Download Gaia DR4 (size)**. The button shows the size of the
   download. Studio installs the files in its catalog folder and shows the
   progress with a **Stop** button.
3. Studio then prepares the picture again, and the note shows
   `Gaia DR4 stars`.

The step says so when Seiza has not published the sky cell yet, and when
the picture crosses the edge of a sky cell, which no single cell covers.
A picture whose plate solve records its date also needs a margin inside
the cell, about 100″ for a picture taken in 2026: see
[Stars are measured where they were when the picture was taken](../docs/STACKING_PREVIEWS.md#stars-are-measured-where-they-were-when-the-picture-was-taken).
Studio does not offer the download while it reads a PSF Guard server's
catalog folder in place. See
[Calibrate against Gaia DR4](../docs/STACKING_PREVIEWS.md#calibrate-against-gaia-dr4).

After you install a model and ONNX Runtime, the Tools controls list the
model's tool: **Seiza noise model** under Denoise, **Seiza sharpen
model** under Sharpen, beside BlurXTerminator, and **Seiza star removal
model** under Star removal, beside StarXTerminator. The sharpen model
measures the stars of the image it sharpens, so it cannot run on an image
with too few stars, such as one whose stars were removed. If Studio had
already opened another copy of ONNX Runtime, restart Studio to use the new
one.

### Remove stars with the Seiza star removal model

The Seiza star removal model removes the stars from an input and keeps
them as an image of their own, as StarXTerminator does. It needs no
license. The starless image and the stars add back to the input exactly.

1. Open **Settings** and install **Seiza star removal model**, about
   60 MB, and **ONNX Runtime**.
2. Select an input's **Star removal** step, or add one, and choose
   **Seiza star removal model** as its tool.
3. Run the tools.

The model removes the stars that the star catalog lists over the picture,
and the stars its own detector finds that the catalog lacks. It needs two
things for that:

- The **Star catalog**, installed in **Settings**.
- A plate solution of the picture. A picture from a PSF Guard server
  usually has one. For any other picture, Studio plate solves the first
  stack before it runs the tools.

Without a plate solution the tools do not run, and the message explains
why the first stack could not be solved. The model does not run on its
detector's stars alone: the detector finds a small share of a picture's
stars, so most of them would stay.

The model expects a star catalog to magnitude 17 or deeper. It reads the
deepest star catalog installed, which can be a deeper one than a plate
solve reads. When the catalog lists stars over the picture only to a
brighter magnitude, many fainter stars may stay in the starless image.
Install the bigger Gaia DR4 set, to magnitude 17, and run the tools
again.

The model reads linear images, so its step removes stars **before the
stretch** only. While the model is the step's tool, clicking **After the
stretch** under **Removes stars** leaves the step where it is, and the
status line explains why. A **Star removal** layer does not list the
model among its tools. To remove stars after the stretch, choose
StarXTerminator.

With the Object catalog installed, the model leaves the bright knots of a
catalogued galaxy in the starless image. A comet stack's stars are trails,
which the model removes along the comet's recorded path.

**Halos kept** is the share of each bright star's halo that stays in the
starless image, from 0 to 1. The rest leaves with the star. The model's
own default is the starting value.

#### Keep halos, spikes and galaxies as inputs of their own

The model separates more than stars. It can give the halos of the bright
stars, the stars' diffraction spikes and the galaxies each as an input of
its own, so you can change one without the others: dim the halos, hide
the spikes, or brighten the galaxies apart from a nebula.

1. Select the **Star removal** step whose tool is **Seiza star removal
   model**.
2. Turn on **Separate halos**, **Separate spikes** or **Separate
   galaxies**. Each is off to start with.
3. Run the tools.

For each setting that is on, Studio adds an input, such as **Ha halos**,
and a layer on top that shows the input in its stack's color with the
**Screen** blend. When the step removes the stars of several inputs, the
layers of one kind go in a group named **Halos**, **Spikes** or
**Galaxies**. The picture looks as it did before, and each part is now a
layer you can hide, dim or adjust.

- **Separate halos** moves the halos that leave the starless image out of
  the stars. **Halos kept** still sets the share that stays in the
  starless image; with it at 1, no halo leaves and the halos input is
  empty.
- **Separate spikes** moves the diffraction spikes out of the stars.
- **Separate galaxies** takes the galaxies out of the starless image. The
  model finds a galaxy from the Object catalog, so install it in
  **Settings** first. A galaxy much larger than the area the model reads
  at once moves whole or stays whole.

The starless image, the stars and the separated parts add back to the
input. A separated part is stretched as its input is, and a **Star
stretch** stretches the stars alone. Tools and Linear steps do not run on
a part: add an adjustment to its layer instead. When you turn a setting
off and run the tools again, the part goes back where it was. Its layer
then shows nothing, and you can remove it.

PSF Studio alone runs this model. A PSF Guard server and its workers do
not, so a picture whose stars the model removed shows on the web once
PSF Studio has run the step and saved the picture.

### Run the models on the GPU and Neural Engine together

On a Mac with Apple silicon, Studio runs the Seiza models on the GPU. It
can also run them on the GPU and the Neural Engine at once, each over a share of the image's tiles, which is faster.
The star removal model runs on the GPU alone with either choice.

1. Open **Settings**.
2. Under **Models**, in **Run on**, click **GPU and Neural Engine**. Click
   **GPU** to go back.

Studio uses your choice for the next run and keeps it for the next start.
Before you change it, consider the following:

- The Neural Engine computes in 16-bit floats. Bright star cores can differ
  by about 1% from a run on the GPU alone.
- Seiza shares the tiles between the two engines each time a model opens,
  so two runs of one step can differ in the same small way.
- A picture's steps that run a Seiza model run again the next time its
  tools run, because what a model runs on is part of what its step was run
  with.

Studio shows **Models** only on a Mac with Apple silicon.

Studio saves your edits automatically. Open the same target or files again
to resume editing. Studio stores pictures under
`%LOCALAPPDATA%\psf-studio\pictures` on Windows and
`~/Library/Application Support/psf-studio/pictures` on macOS.
Set `PSF_STUDIO_DATA_DIR` before launch to use a different folder for Studio
pictures and settings.

## Layout

| Path | Contents |
|---|---|
| `render/` | The canvas: a GPU tile cache and three passes: masks from strokes, layers blended into one image, then the finish steps and the display transform. It depends on wgpu and on `psf-studio-scene` for the tile pyramid. |
| `app/` | The GPUI window, canvas, layer tree, inspector and tools for macOS and Windows. |
| `../crates/shared/psf-studio-scene/` | A document and its tile store as a Seiza picture: the scene, a store's bands and stretches, the planes worked out from the whole image, step settings, and what an export and a late tool need apart from a window. PSF Guard's server builds it too, so it depends on no window toolkit. Its tests run from the repository's root: `cargo nextest run -p psf-studio-scene`. |
| `../crates/shared/psf-studio-core/` | The document model, the tile store, image steps, frame reading and the processing tools, shared with PSF Guard. |
| `color/` | The display transform from two ICC profiles, plus a macOS test utility that compares it with Little CMS and ColorSync. The profiles an export embeds are built in `crates/shared/psf-studio-scene` (`profile`), which PSF Guard's server shares. |
| `experiments/crop/` | Seiza deconvolution previewed on a crop, and `store_bench`, which measures PSF Guard's tile store. |
| `experiments/web/` | The canvas as it was when the web comparison was measured, in WebGPU. |
| `experiments/results/` | The measurements quoted in the design record. |

The experiments answer investigations 1, 3 and 9 of the design record.

## The staged panes

The app shows the staged workflow from the design record: a rail of six
stages, the showing stage's steps or layers on the left, the canvas, and the
stage's own controls on the right. The panes are written against the
document model in `crates/shared/psf-studio-core/src/studio/`, which the app builds
as a dependency, so it needs no build of PSF Guard.

The canvas draws from the document:

- **Stretch:** each band's midtone.
- **Combine:** the layers in list order, bottom first, with each layer's
  color, opacity, visibility, blend mode and its own Curves.
- **Finish:** Curves, Saturation and Heal steps in order, each limited by its
  own painted mask.

Each step's line shows whether it is drawn or only recorded. Linear-stage
steps are recorded only: they are heavy steps for the tile path.

A heal copies from a source that Seiza chooses near the stroke, or from the
point you pick with **Pick a point**. With **Copy** set to **Matched**,
Studio measures what the copy needs so that it meets the brightness and
color around the stroke. Studio measures the match in the background, so a
long stroke does not stop the window: the heal copies its source as it is
until the match is measured. A heal of an input copies its source as it is.

**Open in external editor** exports the picture, adds a layer that shows
the file, and opens the file in the app chosen in Settings; see
[Edit a picture in another app](#edit-a-picture-in-another-app).

## Run the native canvas

```bash
cargo run --release -p psf-studio
```

Drag to pan. Pinch on a trackpad, or scroll with Command held, to zoom. The
tools are icons at the canvas's left edge: choose the Mask brush there and
drag to paint the selected row's mask, choose Mask gradient and drag to
add a linear or a radial gradient to that mask, or choose Crop to
[crop and rotate the picture](#crop-and-rotate-a-picture). Choose Highlight
and drag to point at part of the picture for an assistant connected through
`psf-studio-mcp`; a highlight changes nothing in the picture. The bar above the canvas shows the
settings of the tool in hand, such as the brush's Size, Feather and
Opacity. Hold the pointer over an icon in the
tool strip or the top bar to read its name and what it does; the top bar's
groups and the three kinds of control are described under "The top bar and
the tool strip" in the design record. Drag a band's slider to change its midtone; click a band's name
to turn the band off.

## Open a tile store

Started with no arguments, Studio opens the picture it had open last, or
its start page when there is none. `--example` draws the synthetic document
in place of a picture, and the benchmark draws it too. `--open` opens a tile
store, the file format of `crates/shared/psf-studio-core/src/studio/store.rs`. Write
part of the synthetic document to a store, then open it. The default is 12,000 by 8,000
pixels in eight bands, which takes 4.1 GB.

```bash
cargo run --release -p psf-studio -- --make-store /tmp/synthetic.pgtiles
```

```bash
cargo run --release -p psf-studio -- --open /tmp/synthetic.pgtiles
```

To open a real FITS or XISF frame, write a store from it with PSF Guard,
from the repository's root, and open that:

```bash
cargo run -- studio-store /path/to/master.fits --output /tmp/master.pgtiles
```

The canvas takes the document's size, pyramid levels and bands from the
store. One band is shown as a gray layer, three as red, green and blue, and
any other count as that many layers, up to eight. Each band starts with
Seiza's **Layered, HDR** stretch, with **Faint light** at 0.5 and Seiza's
values for the rest; **Background** sets where the sky lands. With the picture's HDR off, the stretch rolls off to
SDR white. A stretch you add after a band's first one, and a new Output
stretch, start as **Generalized hyperbolic**.

## Drive Studio from an assistant

Install PSF Studio 0.17, open the picture, and leave its window open.
The macOS app includes the local MCP server. Register it with your assistant
using the path for the app you installed. For example, in Codex:

```bash
codex mcp add psf-studio -- "/Applications/PSF Studio.app/Contents/MacOS/psf-studio-mcp"
```

If you installed Studio with PSF Guard, use
`/Applications/PSF Guard.app/Contents/Helpers/PSF Studio.app/Contents/MacOS/psf-studio-mcp`.
In another MCP client, choose stdio and use the executable's full path as the
command, with no arguments. Open a new conversation and ask the assistant to
list the open pictures with `studio_list`. Each window has a local control
socket accessible only to your account. Start Studio with `--no-control` to
turn off assistant access for that window.

On Windows, Studio listens on the same control socket, in your account's
temporary folder, and both PSF Guard installers include the MCP server.
Register `psf-studio-mcp.exe` the same way, with its full path: it is in the
folder PSF Guard is installed in, beside `psf-studio.exe`. When your assistant
opens a picture with `studio_open`, the canvas shows it as it does when you
open it yourself; see [HDR and wide color on Windows](#hdr-and-wide-color-on-windows).

On Linux, register `~/.local/bin/psf-studio-mcp` after running `install.sh`.
With the AppImage, register the AppImage's full path with the argument
`--mcp`. The MCP server then opens each picture from the AppImage. The Linux
canvas uses sRGB, as on Windows.

`studio_crop` drives the Crop tool: it takes the tool in hand, sets the
ratio, the guides, the angle and the frame, drags a handle, commits or
cancels, and can send a drag of the pointer or a press of Return or Escape
to the window. Its `turn` turns the picture 90° left, 90° right or 180°
with no tool in hand.

The server's tools open a window on a copy of a document (`studio_open`),
read what it shows (`studio_state`, whose `tree` lists every row in the
order the left pane shows it, and whose `inputs` list each input's **Stack**
row), select rows and change settings
(`studio_select`, `studio_set_step`, `studio_set_layer`), paint a stroke
of the mask brush or the Heal tool (`studio_paint`, `studio_heal`), wait until the
canvas has caught up (`studio_wait_idle`, which also waits for a heal's match
to be measured), and return the canvas or a region
of the final picture rendered on the CPU as images with their values
(`studio_capture`, `studio_sample`; with `pane`, `studio_sample` renders
what a canvas pane shows, such as a mask in gray). `studio_highlights`
lists the parts of the picture a person drew with the Highlight tool, each
as a rectangle in picture pixels that `studio_sample` takes;
`studio_highlight` draws one for the person to see, and
`studio_clear_highlights` removes one or all. `studio_snapshots` lists
the picture's snapshots; `studio_take_snapshot`, `studio_restore_snapshot`,
`studio_rename_snapshot` and `studio_delete_snapshot` take one, go back to
one, name one and delete one. `studio_rename_input` names a stack as the
picture shows it, or gives it back its default name. `studio_settings`
returns the rows of Settings, `studio_install` installs one row, and
`studio_stop_install` stops an install. `studio_gaia_dr4` returns the Color
calibration step's Gaia DR4 block and clicks its button. `studio_depth_planes`
lists the nebulae and dust clouds nearer or farther than the picture's main
nebula, with their distances, and `studio_add_depth_mask` adds a mask of
them. `studio_video` reads the picture's fly-through video and opens the
video mode, `studio_set_video` changes its settings and stops,
`studio_plan_video_tour` plans a tour of the objects on the picture or of
places the assistant chooses, `studio_video_interest` lists the parts of
the picture worth a closer view,
`studio_video_frame` returns one frame as an image, and
`studio_export_video` writes the video or its frames, as H.264, HEVC or,
for an HDR picture, HDR; see
[Make a fly-through video](#make-a-fly-through-video). Each of these tools
takes `kind`, which chooses the fly-through or the steps video, and
`studio_set_video` changes the steps video's settings and key frames with
`steps`, where a key frame's `view` is `edited` or `picture`; see
[Make a video of the processing steps](#make-a-video-of-the-processing-steps).
See [Let an assistant plan a video](#let-an-assistant-plan-a-video) for
what `studio_video_interest` measures.
`studio_add_file_layer` adds a layer
that shows an image file. `studio_set_background_reference` gives a
Background extraction step its reference image, or removes it. `studio_open_in_editor` exports a picture for an
external editor and adds its layer; it opens no app unless `launch` is
true, so a test can write the file itself. `studio_editor_settings` reads
and sets the editor's file format and app. `studio_model_engines` reads and
sets whether the Seiza models run on the GPU alone or on the GPU and the
Neural Engine at once. `studio_export_workspace` and
`studio_import_workspace` write and open a workspace file.
`studio_scan_frames` reads the headers of folders of frames and lists the
targets found, `studio_stack_frames` stacks one target's lights, or the
panels of a mosaic, into a picture, and `studio_stacking` reads how the open picture was stacked,
whether its folders changed, changes its folders, or updates its stacks.
`studio_server_stacks` reads how the open picture's stacks from a PSF Guard
server stand against the server's list, updates them, or opens the picture
from the other maker's stacks.
`studio_picture_files` reads the open picture's stack files, adds files,
sets what a file holds, and prepares the picture again; see
[Add stack files to an open picture](#add-stack-files-to-an-open-picture).
For light frames, see
[Stack light frames into a picture](#stack-light-frames-into-a-picture).
A window it opens runs `psf-studio`
from beside the server, or `PSF_STUDIO_BIN`. It closes only windows it
opened. `PSF_STUDIO_CONTROL_DIR` moves the sockets for both programs.

The control socket's `resolve_parity` reports how far the canvas's Output
stretch and Texture noise, measured from patches, were from the whole
picture's, the thresholds, and whether the canvas now draws with the whole
picture's values.

## Run the measurements

Keep the window visible and in front while a measurement runs. A covered
window gets no frames.

```bash
cargo run --release -p psf-studio -- --bench results/native.json
```

For the web baseline, start the server, then open the page in the browser to
measure. The page posts its results to `web/results/<name>.json`.

```bash
python3 web/serve.py
```

```bash
open -a Safari "http://localhost:8765/web/index.html?frames=600&name=safari"
```

Print a result file as a table:

```bash
python3 results/summarize.py results/native-render-thread.json results/web-chrome.json
```

## Run the crop preview measurements

```bash
cargo run --release -p studio-crop-preview-spike -- bench results/crop.json
```

For the browser side, start the server, then open the page. The page posts
its results to `web/results/<name>.json`.

```bash
cargo run --release -p studio-crop-preview-spike -- serve
```

```bash
open -a Safari "http://localhost:8766/web/crop.html?name=crop-safari"
```

## Run the color checks

Write the displays' ICC profiles to the current folder as `display-0.icc`,
`display-1.icc` and so on:

```bash
swift color/display-profiles.swift
```

Compare the shader's display transform with Little CMS and ColorSync:

```bash
cargo run --release -p psf-studio-color -- results/color.json display-0.icc
```

On macOS the canvas's surface follows the attached displays: Display P3
with extended range when one of them shows HDR, Display P3 when one shows
wide gamut, and sRGB otherwise. `--output` chooses it instead: `srgb8`,
`p3-8`, `p3-float` or `p3-extended`. Studio composes in Rec. 2020 on the sRGB
curve, and the canvas maps the picture into the surface's primaries: sRGB
for `srgb8`, Display P3 for the others. `p3-extended` also shows an HDR
picture's highlights brighter than white.

```bash
cargo run --release -p psf-studio -- --output p3-extended
```

The panel's **Layer** line shows the pixel format and color space that the
canvas's Metal layer ended up with.

## Measure the tile store

Give it a folder with room for the store: about 1.5 GB for the default
image, and 9.2 GB for the 600-megapixel one.

```bash
/usr/bin/time -l cargo run --release -p studio-crop-preview-spike --bin store_bench -- /tmp/store results/tile-store.json
```

```bash
/usr/bin/time -l cargo run --release -p studio-crop-preview-spike --bin store_bench -- /tmp/store results/tile-store.json 30000 20000 3
```

`--capture <prefix>` writes PNG captures of selected frames during a native
measurement.
