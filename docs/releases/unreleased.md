# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- Exports now report lights that go out without flats. Before, an export
  that could not find a light's flats, for example after the calibration
  folders moved or a Docker volume was mounted at a new path, placed the
  light without flats and reported no problem. Now the export summary, the
  CLI, the WBPP runner, the run dialog and a `MISSING-CALIBRATION.txt` note
  in a download list each light without flats and why: **No matching flat**
  or **Flat files not found**. Calibration files that could not be found
  count as missing on disk, with their paths. With **Leave out lights that
  can't be calibrated** on, a light whose flat files are all missing is
  left out, as a light with no matching flat is.

- The export dialog has **Include calibration frames**. Turn it off to
  export the lights without flats, darks, dark flats or bias frames, for
  example when you calibrate with masters you built in PixInsight. The
  lights keep the folders they would have with calibration frames. The CLI
  has the same option as `psf-guard export --no-calibration`.

- PSF Guard can calibrate frames that include overscan. In **Settings ›
  Processing › Calibration › Rigs**, enter a rig's optical area and
  overscan regions under **Overscan**. Masters and stacks then keep only
  the optical area and subtract the overscan level, measured once per
  frame or per row or column. Frames with `TRIMSEC` and `BIASSEC` headers
  are trimmed without a setting. **Hide overscan in the viewer** draws only
  the optical area in Grid, Detail and Comparison. (#1170)

- PSF Studio on Windows can be driven by an assistant too. Studio listens on
  its local control socket there, and both Windows installers include the
  MCP server: register `psf-studio-mcp.exe`, in the folder PSF Guard is
  installed in, with your assistant. Your assistant can open a picture in
  Windows Studio even before you have started Studio yourself.

- PSF Studio for macOS includes the MCP server. Connect an assistant to a
  running picture using the executable inside the installed app.

- In an HDR picture in PSF Studio, a mask by brightness now covers the
  whole HDR range. **From** and **To** go up to the brightest value the
  headroom allows, where 1.00 is SDR white, so **From** at 1.00 selects
  only what is brighter than white. Before, both stopped at 1.00.
- PSF Studio has a **Compress highlights** adjustment. It brings
  everything brighter than a knee under the brightness you set in
  **Compress to**, keeps each pixel's color, and leaves the rest of the
  picture as it is. Use it for a bright range that a stretch's HDR
  controls do not bring down. Add it from **Adjustment**, or on the
  picture's page in the browser with **Add step**.
- With **HDR** on, PSF Studio's top bar has **In HDR range** beside
  **Clipping**. It draws the picture gray and colors the pixels brighter
  than SDR white, from amber just above white to magenta at the
  brightest value the headroom allows.
- **Setup** under PSF Studio's layers list is now **Picture setup**: it
  sets up the picture, not the program. The button is one line with an
  icon and a border, so it reads as a button and takes less room.

- In PSF Studio, right-click a mask's row for a menu. A computed mask has
  **Duplicate** and **Remove mask**. A layer's mask row has **Use the
  inverse (weak)** or **Use the mask (strong)**, **Edit mask**, **Remove
  mask** and **Select layer**.

- In PSF Studio, the pane layouts in the top bar include **Final picture
  only**: one pane with the final picture, whichever row is selected. A
  mask pane's label is now the mask's name alone.

- PSF Studio's layers list no longer has a **Combined** row, in the app
  and on the picture's page in the browser. To see every layer blended,
  select the top layer. The row's controls are gone with it: set a
  layer's hue and saturation in that layer's controls, a group's palette
  in the group's controls, and an input's tools on the input's row.
  **Balance colors** is removed. On the picture's page in the browser,
  the **Recipe** button at the top chooses a recipe; the page no longer
  has a **Palette** menu.

- Color calibration can predict each star's colors through your filters and
  sensor. Under **Color calibration**, set **Filters** to your filters:
  Chroma, Antlia, Astronomik or Baader LRGB and narrowband, or Chroma Sloan.
  **Sensor** finds the Sony IMX571, IMX455 or IMX585 from the camera's name
  in the reference frame, or you can choose it. The stars then only set each
  channel's overall scale, so a field of stars of similar color still
  calibrates. With **Filters** at **None**, the default, calibration fits the
  stars' colors as before.

- In PSF Studio, a layer's own Tone and color, color mixer, grading,
  Tone curve, white balance or unsharp mask now changes that layer alone.
  Such steps read a neighborhood or the whole image, so the layer and its
  steps are drawn as a group of their own; before, they were not drawn on
  a layer. Painting an input step's mask no longer prepares the picture
  after every stroke: it is prepared once you put the mask brush down.

- In PSF Studio, **Applies to** moves an adjustment or a tool in the layer
  stack to one layer alone, all of its group, the layers beneath it in its
  group, or every layer beneath it in the stack. Select the step, its
  adjustment layer, or a Tone or tool layer, and choose under **Applies
  to**; the step keeps its settings and mask. Every adjustment takes
  all four: white balance, Tone and color, the Tone curve and the others
  that read more than one pixel can be one layer's or one group's own, as
  Saturation can, and dragging one onto a layer or a group nests it there.

- In PSF Studio, inputs and stars take the same adjustments and tools as
  layers, and each applies where you choose. Exposure, Curves, Saturation
  and Green reduction can go on any input or set of stars, and so can any
  tool or a deconvolution, on stars as on stacks. **Applies to** on the
  step chooses that input only, all of its group (such as R, G and B, or
  R, G and B stars), or every input. A tool on a group runs on its inputs
  combined into one color image; a tool for every input runs on each one
  alone. The step menu, opened with a right click on a step, offers the
  same choices for every step. The Inputs and Stars sections nest each
  group's inputs under the group's row. Each input lists every step that
  runs on it, in the order the steps run, with the last on top. A step
  shared with other inputs is marked with ⇉ and says which inputs it
  applies to, so its place among the input's own steps is in view. A line with
  its continuum subtracted takes adjustments but not tools; put the tool
  on its input instead.

- PSF Studio can combine inputs while they are still linear and stretch
  the result, as well as stretching each input first. Select a group of
  layers that shows R, G and B, or the narrowband lines, and nothing else,
  and set **Stretch** to **After combining**. PSF Studio turns off each
  input's Stretch step, keeping its settings, and gives the group an
  Output stretch of its own; select that step to set the stretch. **Each
  input** puts it back. Both orders can give the same picture; choose the
  one that matches how you think about the work.

- PSF Studio has a **Linear fit** step. Select an input of a group in the
  Inputs section, open **Step**, and choose **Linear fit of R, G, B** (or
  of the lines). Each input of the group takes the offset and gain that
  bring its levels to the group's middle input, green or H-alpha, so the
  inputs combine while linear without one tinting the picture. The fit
  reads the sky and extended light and ignores stars that differ between
  the inputs. It has no settings, and the picture is prepared again when
  you add, remove or switch it. With Color calibration on, calibration adjusts after the
  fit: the colors are the ones calibration measures from the stars, and
  the fit still levels the inputs' skies. Without Color calibration, as
  with narrowband lines, the fit sets the balance between the inputs.

- In PSF Studio, an input takes every adjustment a layer takes. Select an
  input, or stars, and choose **Adjustment**: Tone and color, Tone curve,
  White balance, Color mixer, Color grading, Multiscale HDR, HDR to SDR,
  Unsharp mask and Output stretch are offered beside Exposure, Curves,
  Saturation and Green reduction. The adjustment changes the input wherever
  it is shown, before any layer's own steps, and **Applies to** moves it
  to all of the input's group or to every input. An adjustment for a group
  of inputs changes each input on its own. Under **Works on**, choose
  **Combined** to have it work on the group's inputs as one image, where
  their layers are in one group of layers that holds no other layers, as
  the R, G and B stars of an RGB stars part are. Saturation or White
  balance of R, G and B then changes the picture's color. Anywhere else,
  such as in one input's own pane, a combined adjustment still changes
  each input on its own. The step's row in the Inputs or Stars
  section says “combined”, with the group of layers it is combined in. That
  group of layers shows a dimmed row for the step, under its own steps,
  so you can see where it takes effect; click the dimmed row to select
  the step.

- PSF Studio's top bar has **Fit**, **Fill** and **100%**, as Lightroom's
  Navigator does, with Lightroom Classic's keys. **Fit** shows the whole
  picture in its pane, **Fill** fills the pane with it, and **100%** draws
  one pixel of the picture on one pixel of the screen. Press **Z** to go
  between the fitted view you chose last and the zoom you chose last,
  which starts as 100%. **Command-Option-0** is 100%, **Command-=** zooms
  in and **Command-minus** zooms out (Control on Windows).

- PSF Studio opens a target that has more than one current stack of a
  channel, such as an H-alpha stack of 60 s frames and one of 300 s
  frames. Before, it refused the target. Every stack becomes an input.
  The stack with the most integrated exposure is the channel's input, as
  before, and the default picture is made from it. Each further stack is
  listed under **Inputs** as “Ha 2”, “Ha 3” and so on, prepared and
  stretched as the first is, on the same grid. A further stack is in no
  layer until you add one for it. Further stacks of red, green and blue
  form their own group, “RGB 2”, with a copy of the first group's steps,
  so short exposures taken for the stars can be processed and stretched
  their own way: add a star removal to the group, run it, and its stars
  are listed under **Stars** to use in a layer. Preparing the
  picture takes longer for each further set of stacks. A picture you
  opened before keeps its inputs' names and gains the new ones.
  `psf-guard studio-sources` opens every stack the same way, and PSF
  Guard renders such a picture.

- On macOS and Windows, PSF Studio can show the picture in a second window
  that you can move to another display. Click **Second window** in the top
  bar or press **F11**. The window has the picture and a bar that chooses what it
  shows: **Follow selection** shows the row selected in the main window,
  **Final picture** shows the finished picture whatever is selected, and
  **Pin** keeps the window on what it shows now. Use **Selected row only**,
  **Selected row and final picture**, or **Before, selected row and final
  picture** to change the layout. The second window has its own pan and zoom,
  with **Fit**, **Fill** and **100%**. The tools stay in the main window. Both
  windows share the same loaded tiles.

- PSF Studio's top bar shows an export's progress: the file's name, a bar
  with the share of the picture rendered, and the time since the export
  started. Before, only the line under **Export** showed it.

- PSF Studio has keyboard shortcuts for its tools and views, most of them
  Lightroom Classic's. They work while no text field has the keyboard.

  | Key | Result |
  |---|---|
  | **V**, **R**, **Q**, **K**, **M**, **G** | Picks the Pan, Crop, Heal, Mask brush, Gradient or Highlight tool |
  | **Space**, held | Pans with any tool in hand; the tool comes back when you let go |
  | **J** | Shows or hides clipping |
  | **Shift-J** | With HDR on, shows or hides which pixels are brighter than SDR white |
  | **L** | Turns the loupe on or off |
  | **H** | Turns HDR on or off |
  | **,** and **.** | With HDR on, lowers or raises the headroom by half a stop |
  | **D** | Shows the selected row beside the final picture |
  | **E** | Shows the selected row alone |
  | **P** | Shows the final picture alone |
  | **S** | Opens or closes the view stretch |
  | **\\** | Switches to the wipe between before and the selected row; press again to go back |
  | **Y** | Shows before, the selected row and the picture side by side; press again to go back |
  | **Tab** | Hides or shows the tree and the inspector |
  | **F** | Enters or leaves full screen |
  | **F11** | Opens or closes the second window |
  | **1** to **9**, **0** | With the Mask brush in hand, sets its opacity to 10% to 90%, or 100% |
  | **Up**, **Down** | Selects the row above or below in the tree |
  | **Delete** | Removes the selected step. A layer or an input is removed only with **Remove** |
  | **Command-'** | Saves the picture as a variant |
  | **Command-0**, **Shift-Command-0**, **Command-1** | Zooms to Fit, Fill or 100% |
  | **Command-O** | Shows the start page; press again to show the picture |
  | **Shift-Command-O** | Opens or closes the list of PSF Guard servers |
  | **Command-,** | Opens or closes Settings |
  | **?** or **F1** | Turns Help on or off |

  On Windows and Linux, use **Ctrl** in place of **Command**. Each top bar
  button's tooltip shows its key.

- PSF Studio's loupe shows the pixels under the pointer sooner, and the
  activity mark in the top bar no longer flickers as the loupe moves: it
  now comes on once work has been under way for a third of a second.

- In a split view, a drag on PSF Studio's canvas stays in the pane it
  began in. Panning, painting, healing, cropping or drawing a gradient
  past the edge of one pane no longer jumps as the pointer crosses into
  the other pane.

- PSF Studio can save a picture as a variant in PSF Guard. For a picture
  that is on a server, click the save mark in the top bar, then **Save as
  a variant**, or press **Command-'**. The
  picture becomes a new document on the same target, named after the one
  it was, such as “M 27 (variant)”, and the document it was stays in PSF
  Guard as it was last saved. PSF Studio goes on with the variant. Edits
  PSF Studio had not saved to the server yet go to the variant only. To go
  back to the first document, open it from PSF Guard or from **Servers**.

- PSF Studio no longer keeps a processor core busy while a picture is open
  and nothing is changing. Each redraw of the window read the picture's
  record of how it was prepared from disk several times; it is now read
  once and kept until the picture is prepared again. PSF Studio also
  worked out every input's stretch curve again at each tick and redraw,
  only to list which planes it was waiting for; with many inputs and an
  HDR picture that held a core. The list is now kept until the canvas
  draws other scenes.
  And the window itself was drawn about thirty times a second with
  nothing on it changing. It is now drawn when something it shows
  changes, when you do something, and every two seconds otherwise. An
  idle PSF Studio now uses a few percent of a core.

- PSF Studio keeps the stars it stretches or reduces, and the other planes
  it works out from the whole image, beside the picture. Opening the
  picture again reads them and does not work them out again. Up to 16 are
  kept for a picture; the oldest are removed.

- In PSF Studio's layer list, a layer that does not show your latest
  change yet is marked ⟳ and says “updating”: a tool on it has not run on
  what it reads now, its input is waiting to be prepared, or its stars are
  still being stretched. The layers drawn from it, up the stack, are
  marked in gray and say “waiting on a layer beneath”.

- A White balance, Tone or other whole-image step that belongs to one layer
  or one group no longer says “recorded, not drawn yet”. It was drawn; the
  row was wrong.

- PSF Studio's inspector draws a line above the controls that add a step
  to the selected row, and above the row's block of **Order** and actions,
  so they stand apart from the row's settings.

- In PSF Studio's inspector, every row that can be moved or removed ends
  with the same block: **Order**, with **Move up** and **Move down**, then
  the row's actions (**Duplicate**, **Group**, **Ungroup**, **Own
  settings**) with **Remove** last. The block is headed **Step**, **Layer**
  or **Group**. A step of an input now moves with **Move up** and **Move
  down**, as a layer does, in place of **Move earlier** and **Move
  later**: the steps run from the bottom of the list up, so up is later.
  A group's **Delete** is now **Remove with its layers**.

- In PSF Studio, the inspector shows every step the same way, whether it
  belongs to an input, a layer, a group or the whole picture: its
  controls, the tool's state, **Applies to**, its mask, its order, then
  **Remove**. A step you add goes to the same place whether you use a
  menu, drag it, or a script adds it.

- In PSF Studio, **Star stretch** works on any stars, not only the stars of
  R, G and B. Select a stars input and choose **Star stretch** under
  **Stretch**. A new Star stretch applies to the stars of the whole group,
  such as Ha, OIII and SII stars, and stretches them together so each star
  keeps its color. To stretch one input's stars alone, select the Star
  stretch step and choose that input under **Applies to**. Each group of
  stars can have its own Star stretch with its own Amount. Your pictures
  keep the Star stretch they have, on the R, G and B stars: PSF Studio
  saves a picture in the new form when you open it. Lines with
  their continuum subtracted are now a group too, so an adjustment can
  apply to all of them.

- In PSF Studio, **Add input from a file…** in the Inputs section adds a
  stack file to the open picture as a new input. Studio reads the channel
  from the file's FILTER header or its name, such as `M42_Ha.fits`, and
  prepares the picture again with it; the picture keeps its layers and
  steps. Add a layer for the new input to show it. This works for a
  picture opened from files. For a picture from a PSF Guard server, add
  the stack to the target's build in PSF Guard.

- PSF Studio no longer lists **Inputs follow their channel cards** under
  each input. It is a setting of PSF Guard's color previews that Studio
  keeps for them and does not act on.

- In PSF Studio, painting a mask no longer starts the tools after every
  pause. While the mask brush or a gradient is in hand on a row with a
  mask, or the heal or protect tool is, automatic runs wait; the tools run
  once when you put the tool down or select another row. Before, a stroke
  on any layer beneath a tool on the picture, or beneath a tool layer,
  started that tool again at each pause.

- A layer's own tool in PSF Studio now works on the layer without the
  layer's mask, clipping, opacity or blend mode, which apply after the
  tool, so changing them does not run the tool again. If one of your layers
  with a tool already had a mask or was clipped, its tool runs once more.

- NoiseXTerminator on one input no longer offers, or sends, its intensity
  and color settings. A single channel has no color, so the tool reads
  them as its Denoise setting and refused a run with both set; on one
  channel, set **Denoise** and its high- and low-frequency forms.

- In PSF Studio, an input takes adjustments after its stretch. Select an
  input, or one of its steps, and use the **Add to** row under **Inputs**
  (or under **Stars and lines** for stars): **Adjustment** adds Exposure or
  Curves, which change the input wherever it is shown, before each layer's
  own steps; **Tool** adds a processing tool; **Step** adds another Stretch
  or a Deconvolution. Stars take adjustments and a Stretch. An input of R,
  G and B, or of the lines, can also take one for its group together,
  which each input of the group lists.

- PSF Studio's **Star stretch** amount now changes the stars at once. The
  stars of red, green and blue are worked out once, and the canvas applies
  the curve as it draws; before, each change worked out all three again,
  about two seconds on a 26-megapixel picture. With star reduction or the
  stars' HDR headroom on, a change still works them out again.

- In PSF Studio, an input's tool or deconvolution step takes a painted
  mask. Select the step under the input, take the mask brush and paint
  where the step should leave the input as it was, such as a faint
  planetary nebula that BlurXTerminator would shrink like a star. Where the
  mask covers, the input keeps its pixels from before the step, and a star
  removal leaves its stars in place there. The mask applies when the
  picture is prepared; the tool's result is kept, so changing the mask
  does not run the tool again. A color group's tools, such as star removal
  on R, G and B together, take a mask the same way.

- In an HDR picture, PSF Studio's **Star stretch** can take stars above SDR
  white. Select the Star stretch step, or the RGB stars group, and raise
  **Headroom amount**: stars brighter than **Headroom from** take more light,
  up to the picture's peak at 100%. Lower Headroom from to take fainter
  stars, and more of each star's glow, above white. Headroom amount starts
  at 0%, so existing pictures keep their stars at white. PSF Guard's page
  for a Studio picture shows the same two sliders, and the server's renders
  follow them.

- PSF Studio shows the calibration controls: select the **Color
  calibration** step from an L, R, G or B input to choose the **LRGB
  filters**, **Sensor** and **Neutral sky**, or from an H-alpha, OIII or SII
  input to choose the **Narrowband filters** the lines were taken through.
  A change marks red, green and blue as not run; Studio calibrates the
  picture again when it next prepares it, keeping the tools' results and the
  plate solve. Before, Studio had no controls for them, and a change made on
  PSF Guard's page for a Studio picture was not applied until the picture
  was prepared again for another reason.

- One-shot-color stacks from a Sony IMX571, IMX455, IMX585, IMX533 or IMX294
  color camera (ASI2600MC, ASI6200MC, ASI585MC, ASI533MC, ASI294MC and their
  QHY, Player One and ToupTek twins) are now calibrated through the sensor's
  own red, green and blue curves. PSF Guard finds the sensor from the
  camera's name, or you can choose it under **Sensor**. The ASI533MM is
  known too.

- Calibration through curves now models each star as the black body with
  the star's Gaia color, which fits real stars more closely. Install
  **Gaia spectra** in Settings → Storage & backups → Reference catalogs, or
  in PSF Studio's Settings under Catalogs and models, and stars to G 13 are
  predicted from their own Gaia XP spectra. A one-shot-color preview
  calibrated before the spectra were installed is marked out of date.

- A Bayer pattern is now read however the FITS header writes it: in
  lowercase, with spaces or without quotes, and under `COLORTYP` as well as
  `BAYERPAT`.

- In PSF Studio, you can reorder an input's steps, and the steps under
  **Stars and lines**: drag a step above or below another step of the same
  input, where a line shows the gap it will go in, or use **Move up**
  and **Move down**. Stretches now move among the
  stretches too; before, only tools, deconvolution and background
  extraction could be moved, and only with the buttons. Every stretch still
  runs after an input's other steps.

- PSF Studio lists what went wrong in one place. The **⚠** mark at the
  right of the top bar counts the problems: colors not calibrated, tool
  steps whose tool this computer cannot run, a run that did not finish, a
  layer's file that was not read, a picture not saved to the server. Click
  it to see each with why, and what Studio is doing with how far it has
  got. Escape closes the list.

- PSF Studio shows a run's progress on the canvas as well as in the top
  bar. While another picture opens, the canvas shows that picture's
  progress instead of the picture before it.

- Changing a Background extraction, or any other Linear step, in a
  PSF Studio picture that PSF Guard renders no longer runs every tool
  again or plate solves the first stack again. Before, PSF Guard prepared
  the picture's new version in an empty folder, so it ran each input's
  tools and each layer's tools from the start. Now each tool runs again
  only when the image it works on has changed:
  - an input's tool below the changed step keeps its result;
  - a tool on a layer of another input keeps its result;
  - a tool on a stars layer keeps its result when the step changed comes
    after the star removal.

  A tool on a layer drawn from the input you changed still runs again,
  because its image has changed. PSF Studio's own preparation already kept
  an input's tool results; its layer tools now follow the same rule, and
  its status line no longer says it is plate solving when it reads a kept
  solve.

- PSF Studio no longer downloads each stack's clipping map when it opens a
  target from PSF Guard, unless the picture subtracts continuum. The map is
  as large as the stack, so opening a target took about twice as long as it
  needed to.

- Color calibration now measures stars before StarXTerminator removes them.
  Before, a color preview whose R, G or B channel had a star removal step
  was calibrated on the starless channel, and too few stars were left to
  measure. PSF Guard now measures the gains on the stacks as loaded and
  applies them to the starless channels; the card says `measured before star
  removal`. PSF Studio already measured the stacks as registered.

- In PSF Studio, the Color calibration step can calibrate H-alpha, OIII and
  SII: select it from a line's input and choose its **Narrowband filters**,
  at 3 to 12 nm from Chroma (measured), Antlia, Astronomik or Baader.
  The gains make emission lines of equal flux come out equal, allowing for
  each filter's width and the sensor's efficiency at each line. It is off by
  default, and needs a field with many bright stars.

- PSF Studio can open a mosaic project's mosaic. The **PSF Guard** panel
  now lists the mosaic first among the project's targets, by the name the
  server gives it, with its channel stacks: one stack of the whole mosaic
  for each filter. Choose it and open it as you open a target. On the
  stacks page, the pictures made from a mosaic are listed under **Mosaic**.
  Before, the panel listed only the project's panels, so the mosaic's
  stacks could be opened only from the stacks page's link. A mosaic has no
  reference frame, so PSF Studio and the server's render of the picture
  plate solve the mosaic's first stack itself, and Color calibration uses
  that solve. Before, a mosaic's colors were left as stacked with the
  message "a mosaic needs a solve of its canvas".

- PSF Studio has two more steps for the finished picture, under **Add
  step**. PSF Guard's page for a PSF Studio picture offers them as well,
  and the server renders them.
  - **White balance** has **Temperature** (below 0 bluer, above 0
    yellower) and **Tint** (below 0 greener, above 0 more magenta). Both at
    0 leave the picture as it is.
  - **Unsharp mask** sharpens the picture's brightness and keeps its color.
    **Amount** is how much detail is added, **Radius** the size of the
    detail in pixels, **Threshold** the difference left unsharpened so sky
    noise is not sharpened, and **Masking** limits the step to edges.

- PSF Studio has a **Highlight** tool for pointing at part of the picture
  when you work with an assistant connected through `psf-studio-mcp`. Press
  **G**, or choose Highlight in the tool strip, then press at the centre of
  the part and drag out. Each pane outlines every highlight in yellow
  with its number, and the
  assistant reads where they are (`studio_highlights`), so "this" or "here"
  means the part you drew. The assistant can draw highlights too, to point
  something out to you. **Remove last** and **Remove all** are in the bar
  above the canvas. A highlight changes nothing in the picture and is not
  saved with it; opening another picture removes it.

- PSF Studio has a **Mask gradient** tool. It adds a linear or a radial
  gradient to the mask of the selected layer, layer's adjustment or Finish
  step, so the row applies in part of the picture and fades out.
  - For a linear gradient, press where the row starts to apply and drag to
    where it applies in full.
  - For a radial gradient, choose **Radial** in the bar above the canvas,
    press at the centre and drag out to set the width and height.
    **Feather** in the inspector sets how much of the ellipse the fade
    takes.
  - **Strength** sets how strongly a gradient applies where it is full. At
    40%, a gradient that adds raises the mask to 40% there, so the row
    applies at 40%; a gradient that subtracts lowers the mask to 60%. Set
    it in the bar above the canvas before you draw, or change each
    gradient's own **Strength** in the inspector afterwards.
  - **Subtract** takes a gradient away from the mask. **Invert** exchanges
    where a gradient applies and where it does not, and **Remove** deletes
    it. Gradients are drawn beneath the mask's brush strokes, so you can
    paint or erase over one.
  - The canvas shows a gradient's guide lines while the tool is in hand or
    the mask's overlay is on. To move a gradient, remove it and draw it
    again: its guides cannot be dragged yet.
  - PSF Guard's server renders a picture's gradients. Its page for a
    picture does not add or change them.

- PSF Studio exports JPEG. Choose **JPEG** under **Format** in the Final
  picture's **Export**.
  - A picture that is not HDR is written as an 8-bit JPEG in Display P3,
    with its color profile.
  - To write PNGs and JPEGs in another color space, open **Settings** and
    choose **sRGB** or **Rec. 2020** under **Export**. PSF Studio keeps
    the choice. PNG exports were always Display P3 before.
  - An HDR picture is written **With a gain map** by default: the file
    holds an SDR rendition, which any program shows, and a gain map, with
    which an HDR display shows the brightest areas above SDR white. macOS,
    iOS, Android and Chrome read such files. Choose **SDR only** to leave
    the gain map out.
  - The SDR rendition is the picture as it is up to four fifths of SDR
    white. Brighter areas are compressed beneath white, and each pixel
    keeps its hue.
  - PSF Guard's page for a PSF Studio picture exports JPEG too, in sRGB,
    with a gain map for an HDR picture.

- PSF Studio's **Settings** shows the version and the commit the program
  was built from, under **About PSF Studio**.

- In PSF Studio, the note under the histogram no longer moves the controls
  beneath it while the picture is read again. The line under the chart
  shows **Updating…** until the histogram is of the picture as it is now.

- PSF Studio opens a target that has both PSF Guard's stacks and WBPP's
  masters. It opens from PSF Guard's stacks by default. To use WBPP's,
  choose **Stacks WBPP made** in the **Stacks** column of the **PSF Guard**
  panel before you open the target. Before, PSF Studio refused such a
  target because each channel had two stacks. **Open *target* in PSF
  Studio** on the stacks page and the server's render of a picture also use
  PSF Guard's stack when a filter has both.

- On a project's stacks page, **PSF Studio documents** now have a framed
  section of their own above the color stacks, so the pictures do not read
  as color stacks. Inside it the documents are listed by target, each
  target's newest save first. When the page shows one target, the section
  shows that target's documents only.

- PSF Studio offers the three narrowband lines in every order. Beside
  **SHO** and **HSO**, a picture with SII, H-alpha and OIII can start from
  **SOH**, **HOS**, **OSH** or **OHS**; a palette's name gives the inputs
  shown as red, green and blue. PSF Guard's color previews already had
  these orders. A new picture still starts as SHO. Two tinted palettes are
  new as well: **SHO, orange and blue** and **HOO, orange and blue**.

- A new PSF Studio picture made from red, green and blue together with
  narrowband lines (SII, H-alpha and OIII, or H-alpha and OIII) now starts
  as **Narrowband with RGB stars**: the nebula from the lines, with the
  stars of red, green and blue over it. Before, it started as an RGB
  picture and the lines were not used. PSF Studio removes the stars with
  your star removal tool as the picture opens; without one, the picture
  opens and the status line says a star removal tool is needed. A
  luminance input beside them is not used at the start. Pictures you
  already have keep their recipe.

- The server now renders PSF Studio pictures itself. On a project's stacks
  page, the preview beside each PSF Studio document is the server's render
  of its newest revision, made with the code PSF Studio's export uses from
  the target's current channel stacks. You do not need to do anything: the
  server prepares and renders a picture the first time the list shows it,
  the header's job list shows **Preparing *picture*** and **Rendering
  *picture*** with Stop, and the uploaded preview is shown until the render
  is ready. When the target's stacks are built again, the server renders
  the picture again in the background. The server runs the picture's
  processing tools on its own worker or a remote worker. When it has no
  worker with a tool, it renders the picture without that tool and the
  tools that run after it, and the list shows **Not drawn on the server:**
  with what was left out. A picture made
  from stack files on another computer keeps its uploaded preview. What the
  server prepares and renders is kept under `studio/` in the database's
  cache folder and counts toward the cache's storage limit. See
  [The picture the server renders](../STACKING_PREVIEWS.md#the-picture-the-server-renders).

- PSF Studio no longer loads the same tiles over and over on a picture
  with many inputs or in a large window. Before, the activity mark could
  list a changing number of tiles loading and "sampling the picture for
  the histogram" for a minute or without end, because tiles were dropped
  to make room while the canvas still needed them. The activity mark now
  lists the tiles loading by what waits for them, such as the canvas or
  the histogram. While the histogram is read again, the inspector shows
  how many patches are read and that the chart is of the picture before
  the last change.

- PSF Studio's tree now reads bottom to top, like a layer panel: each row
  uses the rows below it. **Final picture** is at the top, then the layers,
  the masks, **Stars and lines** (which now starts open), and the inputs.
  Each input has a new bottom row, **Stack**, which shows the channel stack
  before any step and lists what PSF Studio knows about its file. Selecting
  the input's own row now shows the input after its steps, as the layers
  receive it. A new step or layer appears at the top of its group.
  **Picture setup** stays at the foot of the tree and no longer scrolls with the
  rows. Your pictures are unchanged, and you do not need to do anything.

- PSF Studio shows its own icon in the Windows taskbar, Start menu, and
  File Explorer.

- A new stretch now starts as **Layered, HDR** in PSF Studio and in the web
  UI. In PSF Studio, a new picture's inputs start with it, where they
  started with **Layered**; with the picture's HDR off it rolls off to SDR
  white. A stretch you add after an input's first one, and a new Output
  stretch, still start as **Generalized hyperbolic**. In the web UI,
  **Layered, HDR** is a new choice under **Model**, with PSF Studio's
  settings: **Background**, **Black point**, **Contrast**, **Knee**, **Core
  compression**, **Core from, σ**, **Core size, px** and **Sky floor**.
  **View processing** on a stack with no processing applied opens with it
  selected, and **Add stage** on a color build's input with no stretch
  stage adds it, where both started as **Auto MTF**. Previews and color
  builds are SDR, so the brightest structure rolls off to white. Nothing
  you have saved changes: a stack with no processing applied is still drawn
  with Auto MTF until you click **Apply processing**, and stretches, setups
  and the **Default** Color setup keep their stretch.

- A stretch you choose in the web UI now starts from the same values as in
  PSF Studio. Four kinds start differently than before: **Asinh** at a
  strength of 50, where it was 10; **Percentile asinh** at percentiles of
  0.001 and 0.999 and a strength of 50, where they were 0.01, 0.995 and 10;
  **MTF** at a midtone of 0.25, where it was 0.5; and **Generalized
  hyperbolic** at a local intensity of 4 and a symmetry point of 0.2, where
  both were 0. Stretches and processing setups you have saved keep their
  values.

- One-shot-color cameras now take the same path as mono setups. PSF Guard
  splits a color camera's stack into channel stacks after it is built:
  red, green and blue, or the H-alpha and OIII a dual-band filter passes.
  Choose the mode with **Split into** on the stack's card; PSF Guard
  suggests one from the filter's name, such as dual narrowband for
  `L-eXtreme`. A change of mode splits the stack as a job you can follow
  and stop in the header, and **Split the stack** runs a split again
  after one failed or was stopped. **Combine channel stacks** then offers RGB, or the HOO and
  Foraxx-HOO palettes, and narrowband with RGB stars for a target with a
  broadband set and a dual-band set. **Open in PSF Studio** opens the
  channel stacks. PSF Studio also opens a three-plane stack file directly:
  click **Open**, choose the file, and change its mode under **Setup ›
  One-shot-color stacks**. The dual narrowband modes assume a Sony IMX571
  color sensor (ASI2600MC, QHY268C); see
  [one-shot-color processing](../design/osc-processing.md).

- N.I.N.A.'s XISF lights from a color camera are now stacked in color.
  Their Bayer pattern is written in a form Seiza did not read, so they
  stacked as mono frames of the raw mosaic. Every stack is marked out of
  date once after this update, and every color preview is composed again,
  because Seiza's stacking version moved; rebuild the stacks of such a
  camera.

- Stacks keep small stars sharp. Registration resampled stars of about
  2 pixels FWHM with a softer kernel, so they came out 7–10% wider than
  PixInsight's StarAlignment makes them. Every stack is marked out of date
  once more after this update, and every color preview is composed again;
  rebuild a stack to get the sharper stars.

- Background extraction has a second method, **Multiscale**, for a
  gradient that a plane or a gentle curve cannot follow, such as a glow
  from one corner of the frame. It models the background from the whole
  frame down to a scale you choose, and leaves stars and objects smaller
  than about half that scale out of the model. In PSF Studio, select a
  **Background extraction** step and choose **Multiscale** under
  **Method**, then set **Scale**, **Smoothness** and **Object protection**;
  regions drawn with **Protect** apply to it, and a change takes effect
  when the tools run. In PSF Guard, choose **Multiscale** under **Surface
  model** in a color preview's background settings. Pictures and setups
  that use the existing method are unchanged.

- GraXpert can extract the background. Install GraXpert and run a
  background extraction with its **AI** method once, so GraXpert downloads
  its model; PSF Guard and PSF Studio never download it. In PSF Studio,
  select a **Background extraction** step and choose **GraXpert** under
  **Method**, then set **Smoothing** and **Correction** (Subtraction or
  Division). In PSF Guard, check **GraXpert** under **Background
  extraction** in a stack's processing tools; **Settings › Processing ›
  Processing tools** shows whether it is ready and on which computers. A
  worker runs it too: `--work graxpert` accepts only GraXpert, and
  `--graxpert PATH` gives the program when it is not where its installer
  puts it. See [GraXpert](../STACKING_PREVIEWS.md#graxpert).

- In PSF Studio, a **Background extraction** step with the **Multiscale**
  method can use a **Reference image**: another picture of the same sky
  without this picture's gradient, such as a wider field or a survey
  image. Click **Choose…** and choose a FITS, XISF or TIFF file. Studio
  copies it into the picture's folder, places it on the picture by the two
  plate solutions when the tools run, and removes what the picture has and
  the reference has not, so a large object is not taken for background.
  The reference must be linear and have no gradient of its own. PSF Guard's
  color previews do not offer a reference image, and Studio does not fetch
  survey images. See
  [Use a reference image](../../studio/README.md#use-a-reference-image).

- A full backup now holds each catalog's PSF Studio pictures: every
  picture's record, its revisions and its history, under
  `catalogs/<slug>/studio/` in the archive. It leaves out a picture's image
  files (exports, previews, files saved from an editor and files that layers
  show), as it leaves out FITS and XISF frames, and `manifest.json` lists
  each one with its size and SHA-256 so you can copy them yourself. The
  archive's `README.txt` explains how to put the pictures back.

- PSF Studio's **Crop** tool now shows the whole picture with a frame over
  it, dimmed outside the frame, and crops only when you commit. Drag a
  handle to resize the frame, inside it to move it, and outside it to
  rotate the picture. Press Return or click **Commit crop** to crop, as one
  edit that Undo takes back; press Escape or click **Cancel crop** to keep
  the crop the picture had. Taking another tool in hand commits the frame.
  - **Ratio** keeps the frame to Original, 1:1, 4:5, 5:4, 3:2, 2:3, 4:3,
    3:4, 16:9, 9:16 or a custom ratio, and **Swap** changes its width and
    height.
  - **Guides** draws the rule of thirds, a grid, diagonals, the golden
    ratio, a golden spiral or a centre cross inside the frame. Guides are
    never exported.
  - **Angle** rotates the picture from -45° to 45°, and **90° left** and
    **90° right** turn it a quarter turn. The canvas and an export show
    the rotated crop. An export resamples the rotated picture with
    Lanczos-3, which keeps fine detail and small stars sharp; the canvas
    shows a faster, slightly softer preview. Masks, heals and protected
    regions stay on the sky they were painted on.
  - Taking the tool in hand again shows the whole picture with the crop
    you set, so you can widen it.
  - While the crop is rotated, **Add › Layer › From a file…** takes only a
    file of the picture's whole size, and the picture's preview on a PSF
    Guard server shows the largest upright part of the crop.
  - A picture you cropped before this change opens with the same crop. You
    do not need to do anything.
  See [Crop and rotate a picture](../../studio/README.md#crop-and-rotate-a-picture).
- PSF Studio can show an image file as a layer. **Add › Layer › From a
  file…** adds a TIFF, PNG, FITS or XISF file on top of every layer; set
  its opacity and blend, mask it, adjust it, hide it or remove it like any
  layer. The file must be the size of the picture or of its crop. The
  picture keeps its own copy, and while the file you chose is still there
  the layer follows it: save the file again and the layer shows the new
  content. Studio reads the file's values as display values in the
  picture's working space and does not read a color profile from it.
- **Open in external editor** in PSF Studio now adds a layer. It writes
  the picture as a 16-bit TIFF, adds a layer on top that shows the file,
  and opens the file in its default app. Save it there and the layer shows
  the edit; hide or remove the layer to go back to Studio's picture. The
  button is under **Final picture** and in every row's **Export** section,
  and on the layer itself to open its file again.
  - A picture you edited in another app before this change opens with the
    edit as a layer named **Edited in another app**. You do not need to do
    anything.
  - The edit of a cropped picture now lines up with the picture. Before, it
    came back shifted by the crop's offset.
  - An input's pane shows the input. Before, every pane showed the edited
    file.
  - For a picture on a PSF Guard server, each layer's file is saved to the
    project with the picture and downloaded when another computer opens it.
- PSF Studio can move a picture to another computer as one file, with no
  PSF Guard server. **Export workspace…** under **Final picture** writes a
  `.psfstudio` file with the picture's edits, its history, the files its
  layers show and its channel stacks. **Import workspace…**, there and on
  the start page, opens one as a new picture and prepares it from the
  stacks. Studio checks every file in a workspace and refuses one that was
  changed or damaged.
- Choose where the server keeps each database's PSF Studio files: its
  pictures and their history, files saved from an external editor, image
  files that layers show, and exports. **Settings › [database] › Database &
  files › Edit database › PSF Studio files** shows the folder in use and
  how many pictures and exports it holds. To use another folder, enter it,
  click **Preview move** to see how many files and how much data would
  move, then **Move files**. PSF Guard copies the files before it removes
  them from the old folder, never overwrites a file, and offers **Finish
  move** or **Undo move** if a move stops part way. A move carries only
  PSF Studio's files, so any other file in the old folder stays there, and
  PSF Guard refuses a new folder that overlaps an image folder or the
  server's cache, stack or calibration folders. If the folder you chose is
  on a drive that is not connected, PSF Guard shows that the folder was not
  found and saves nothing until the drive is back. Your current setup
  keeps its folder; you do not need to do anything. Changing a database's
  URL name no longer leaves its PSF Studio pictures in the old name's
  folder.

- PSF Studio has two new adjustment layers under **Add › Adjustment**
  that change the large-scale brightness of a picture and keep its fine
  detail. Each takes a mask and an opacity like any adjustment layer, and
  the canvas and an export show the same result.
  - **Multiscale HDR** shows the structure in a bright core, such as
    M 42's or M 31's. **Amount** sets how far the core's brightness moves
    and **Starts at** the brightness where the layer begins; darker areas
    stay as they are. **Into headroom** chooses where the change goes: at
    0 the core is compressed beneath white, as PixInsight's
    HDRMultiscaleTransform compresses it, and at 1 it rises above white in
    an HDR picture. In a picture that is not HDR the layer only compresses.
  - **HDR to SDR** brings the areas of an HDR picture that are brighter
    than white back under white and keeps the detail that clipping at
    white would flatten. **Starts at** is the brightness beneath white
    where compression begins. Nothing beneath the layer is brighter than
    white after it.
  - In both, **Scale** is the size, in pixels of the picture, above which
    structure counts as large-scale, and **Detail** strengthens the detail
    where the brightness moved. The eyedropper beside **Starts at** sets
    it from a click on the picture. Stars get no halos.
- PSF Studio has a **Tone curve** adjustment layer under **Add ›
  Adjustment**, with a curve editor in the right pane. The editor draws
  the curve over a histogram of the brightness the layer receives. Click
  the curve to add a point, drag a point to move it, and drag it out of
  the square to remove it; a curve has up to 16 points and never turns
  back. Under the editor, **Shadows**, **Darks**, **Lights** and
  **Highlights** each brighten or darken one part of the range, and
  **Shadows end**, **Darks end** and **Lights end** move where the parts
  meet. **Applies to** chooses **Luminance**, which keeps each pixel's
  color, or **RGB**. An HDR picture keeps its highlights: brightness above
  SDR white continues along the curve's slope at white.
- PSF Studio has two new adjustment layers under **Add › Adjustment**,
  modeled on Lightroom's color panels. **Color mixer** changes the hue,
  saturation and luminance of red, orange, yellow, green, aqua, blue,
  purple and magenta separately: turn a narrowband picture's green toward
  gold, or mute one color, without changing the others. **Color grading**
  tints the shadows, the midtones, the highlights and the whole picture,
  each with a hue, a strength and a luminance; **Blending** sets how far
  the three overlap and **Balance** where the shadows end and the
  highlights begin. Both keep each pixel's brightness when they change its
  color, keep an HDR picture's highlights, and take a mask and an opacity
  like any adjustment layer.
- **Seiza sharpen model** is a new **Sharpening** tool beside
  BlurXTerminator, in PSF Guard and in PSF Studio. It needs no RC-Astro
  license: it runs Seiza's learned sharpen model through ONNX Runtime, as
  the Seiza noise model does. Neither program downloads the model, about
  1 GB, until you ask for it.
  - In PSF Guard, click **Download** beside **Seiza sharpen model** in
    **Settings › Processing › Processing tools**, then choose it under
    **Sharpening** in a stack's **View processing**, a channel card or a
    color build. On a worker, run `psf-guard-cli noise-model download
    --sharpen-model`, or click **Download sharpen model** under **Seiza
    models** in the desktop app's **Worker on this computer**, then restart
    the worker. `--work sharpen-model` limits a worker to it.
  - In PSF Studio, **Settings › Catalogs and models** has a **Seiza
    sharpen model** row. Studio reads the model of a PSF Guard server on
    the same computer where it is, downloads another server's copy, or
    installs it from Seiza. The Sharpen menu of an input then lists
    **Seiza sharpen model**.
  - **Stars** and **Detail** set how far stars and everything else are
    sharpened, and **Hold back fine noise** and **Hold back broad noise**
    keep the model from sharpening noise. The model measures the image's
    stars, so it cannot run on an image with too few of them. See [Seiza's
    sharpen model](../STACKING_PREVIEWS.md#seizas-sharpen-model).
- In **Settings › Processing › Processing tools**, the button that
  downloads ONNX Runtime and the noise model together now reads
  **Download ONNX Runtime and the noise model**; it read **Download
  both**. In the desktop app's **Worker on this computer**, the **Noise
  model** group is now **Seiza models**.
- PSF Studio has a **Settings** page, opened from the top bar or the start
  page. **Catalogs and models** shows whether Gaia photometry, the star
  catalog, the blind index, the Seiza noise model and ONNX Runtime are on
  your computer, and installs the ones that are missing. When Studio is
  connected to a PSF Guard server on the same computer, it reads the
  server's files where they are and copies nothing. From a server on
  another computer, click **Download from *server***. Otherwise click
  **Install** to download from Seiza. Each install shows its progress and
  can be stopped.
- When PSF Studio could not calibrate a picture's colors because a catalog
  is missing, the Color calibration step shows an **Open Settings** button.
  After you install the catalog, **Run tools** calibrates the picture.
- PSF Guard lists its catalog and noise model files for a connected PSF
  Studio at `/api/astrometry/catalogs/files` and sends each file from
  `/api/astrometry/catalogs/files/{key}`, with `Range` support. Both need
  the same sign-in as the rest of the API.
- PSF Studio runs the processing tools and prepares pictures itself. You
  no longer need PSF Guard installed on the same computer to open a
  target from a server, to use **Run tools**, or to run BlurXTerminator,
  NoiseXTerminator and StarXTerminator; RC-Astro's tools need RC-Astro's
  `rc-astro` program, and the Tools controls say when it or a license is
  missing. A picture whose tools this computer cannot run still opens,
  with those tools listed under **Run tools**. PSF Studio's own disk image
  and the copy inside PSF Guard are the same app.
- The Windows Setup EXE and MSI install PSF Studio with PSF Guard. Open it
  from the Start menu or use **Open in PSF Studio** from a target's stacks.
  Studio opens, edits, and exports stack files. It uses Windows keyboard
  shortcuts and stores PSF Guard sign-ins in Windows Credential Manager.
- On a Mac, pinch on the trackpad to zoom PSF Studio's canvas. The zoom
  follows the point between your fingers.
- PSF Studio's **Star stretch** amount now changes the RGB stars on the
  canvas. Before, a picture whose inputs used the layered stretch had its
  stars stretched with them when it was prepared, and the amount did
  nothing. Pictures prepared before list red, green and blue under
  **Run tools**; run them once to prepare the stars again.
- **Star reduction** in PSF Studio is now drawn for stars whose input has
  a background correction, which were left unreduced.
- **Star reduction** now draws each star smaller and keeps its colors, in
  PSF Studio and in PSF Guard's **RGB star reduction**. At 100% each star
  is about half its size, bright cores are dimmed more than faint stars,
  and the faintest stars fade out. Before, reduction dimmed small stars
  without making large ones smaller and turned colored stars grey. Seiza's
  color output version changed with it, so color previews are composed
  again the next time they are viewed. For a color-calibrated preview with
  RGB star removal, that runs star removal on its RGB again.

- PSF Studio opens the picture you had open when you last used it, with
  the same row selected. Before, it started with a generated example
  picture every time.
- When PSF Studio has no picture to open, it shows a start page in place
  of the example. The page lists your recent pictures, newest first, and
  has **Choose stack files…** to start a new picture from one stacked FITS
  or XISF file per filter, and **Choose a server and target…** to open one
  from a PSF Guard server. Each block explains what to choose and what
  Studio does with it.
- **Open** in PSF Studio's top bar shows the same page over the picture
  you have open. Click a recent picture to switch to it, or **Back to the
  picture** to carry on. Before, **Open** went straight to a file dialog
  with no explanation of which files to choose.
- PSF Studio's top bar is in groups, with icons where a word is not
  needed: the picture (its name, **Open**, **PSF Guard**), Undo and Redo,
  the pane layouts and **View stretch**, HDR, then Clipping and the Loupe.
  Hold the pointer over an icon to read its name and what it does. The
  pane layouts are one joined set with the layout in use lit; switches
  such as HDR, Clipping and the Loupe are lit while they are on.
- The pane layouts in PSF Studio say what they show. Their tooltips name
  each pane: for example, **Before, selected row and final picture** shows
  the picture before the selected row, the picture after it, and the final
  picture. They were With final, Before,
  after, final, Wipe and Single.
- PSF Studio's tools (Pan, Mask brush, Heal, Crop, Protect) are a strip of
  icons at the canvas's left edge. A tool that cannot be used with the
  selected row is dimmed, and its tooltip says why.
- The settings of the tool in hand are in a bar above PSF Studio's canvas,
  beside the tool's icon and name: Size and Feather for the brushes, Paint
  or Erase and Opacity for the mask brush, Source and Copy for the heal
  brush. Hold the pointer over a setting to read what it does. They were in
  the inspector among the selected row's controls. The inspector now shows
  the selected row only; a row's mask has its Blur, **Overlay** and **Undo
  stroke** there under **Painted mask**.
- **View stretch** in PSF Studio opens a panel under its button and no
  longer replaces the selected row's controls. Close it with the button,
  the panel's close button or Escape. The view stretch is for looking
  only: it is not saved with the picture or exported.
- On a Mac, PSF Studio's canvas now uses what the display can show: the
  Display P3 colors of a wide-gamut display, and brightness above white
  for an HDR picture on a display that shows HDR, such as a MacBook Pro's
  built-in display. Before, the canvas was limited to sRGB unless Studio
  was started from a terminal with `--output`.
- Each pane's label in PSF Studio shows which stretch the pane is drawn
  with: **Document stretch** when the picture's own Stretch steps draw it,
  as an export has it, or a lit **View stretch** when nothing stretches
  what the pane shows yet. Click a lit marker to open the View stretch
  panel.
- The **Editing** line above PSF Studio's canvas starts with the name of
  what is selected, then says in a few words what it is and what it
  changes: "Local contrast · adjustment of the layers beneath it" in place
  of "the adjustment Local contrast, of every layer beneath it".
- In PSF Studio, layers are added from the layers list, in one row after
  **Add**: **Part**, **Layer**, **Adjustment** and **Tool**. A layer goes
  into the selected part, and an adjustment or a tool goes right above the
  selected layer, or on top of every layer when no layer is selected.
  **Recipe** is at the end of the heading over the layers. Before, these
  were menus in the right pane named "Add above" and "Add on top".
- PSF Studio's histogram is always at the top of the right pane and shows
  what the selected row's pane shows: an input, the layers up to a layer,
  the combined picture or the final picture. Click the chart to switch
  between a linear and a logarithmic scale; the logarithmic one shows the
  few bright pixels of a mostly dark picture. Hold the pointer over the
  chart for a larger, finer one with the median and mean brightness.
  Before, only the Final picture and a few steps had a histogram.
- PSF Studio has an eyedropper on settings that are a brightness of the
  picture: a generalized hyperbolic stretch's **Symmetry point**,
  **Protect below** and **Protect above**, and the
  **From** and **To** of a mask by brightness. Click the eyedropper at the
  end of the setting's row, then a point of the picture. The setting takes
  the brightness there, as the step receives it.
- Curves in PSF Studio keeps an HDR picture's highlights. Before, a
  Curves step or adjustment flattened everything brighter than white to
  white.
- With **HDR** on, PSF Studio shows **Shown in SDR** beside the button
  when the display or the canvas cannot show brighter than white, and
  explains that the highlights are clipped on screen and kept in the
  picture and its HDR exports. The HDR button is the word **HDR**.
- In PSF Studio's layers list, **Final picture** is under a **Picture**
  heading, apart from the masks.
- In PSF Studio's layers list, each layer has an eye to show or hide it,
  in place of the words "shown" and "hidden". A right click on a layer
  opens a menu with **Hide** or **Show**, **Move up**, **Move down** and
  **Remove**. While a layer is dragged, a line marks the gap it will go
  to; a row lights only when the layer would go into it, as a group's
  member or as a layer's own adjustment.
- PSF Studio's top bar shows where the server copy of a picture stands as
  an icon beside the picture's name: saved, saving, or not saved, with the
  sentence in its tooltip. Before, the sentence was text in the bar and the
  controls after it moved each time it changed. A second mark beside it is
  lit while Studio is still working, and its tooltip lists what.
- While a picture opens in PSF Studio, a line at the foot of the canvas
  says the picture is still being built, until the canvas shows it as the
  document has it.
- PSF Studio's two side panes can be made wider or narrower: drag the
  edge between a pane and the canvas. Studio remembers both widths. Its sliders are laid out in columns, with the
  name at the left, the slider in the middle and the value at the right,
  so names and values line up from row to row. Some long names are
  shorter: **Protect below** and **Protect above** on a generalized
  hyperbolic stretch, **Knee**, **Core from, σ** and **Core size, px** on
  a layered HDR stretch, and **Compress from** on a median anchor stretch.
- PSF Studio's sliders can be set finely. Hold Shift while dragging any
  slider to move it a tenth as far as the pointer. On the sliders shown
  with two decimals (stretch settings, Tone and color, the narrowband
  balance, an adjustment's amount, the HDR knee and the view stretch),
  click the number to type a value with as many digits as you want; a
  value with more than two decimals is shown with them. A plain drag still
  lands on two decimals. Every other slider in the right pane takes a
  typed number too, to the digits it shows: click the 40 of **Opacity
  40%**, type, and press Return.
- With **HDR** on, PSF Studio's histogram runs to the picture's peak
  instead of ending at white, with a line at SDR white, so the highlights
  above white show.
- PSF Studio plate solves the first stack of a picture from a PSF Guard
  server when the server has no solve of it, so color calibration works
  there. It needs the star catalog, which **Settings** installs. Before,
  such a picture was left uncalibrated.
- PSF Studio can export any row, not only the final picture: select an
  input, a step, a layer or a mask and open **Export** under its controls.
  The file holds what that row's pane shows at full resolution, as TIFF,
  PNG, AVIF, FITS or XISF. An input before its Stretch step is written
  linear, and one input or a mask has one channel in FITS, XISF and TIFF.
- In PSF Studio, a tool chosen for an input that no layer uses no longer
  starts a run by itself, since a run prepares every input again. **Run
  tools** runs it, and it runs when a layer uses the input.
- PSF Studio's histogram no longer shows spikes in a regular pattern. They
  came from the canvas holding 16-bit samples, which a steep stretch
  spreads apart; the counts are now smoothed. **Settings › Canvas ›
  Samples** makes the canvas hold 32-bit samples, at once and for later
  starts, at twice the graphics memory, and the histogram is then drawn as
  counted. Exports always used the picture's full precision.
- The histogram of one input in PSF Studio is drawn in gray. It showed
  red, green and blue bars that did not line up.
- While a PSF Studio eyedropper is waiting for a click, the pointer over
  the picture is a crosshair and the loupe is on. On a **Tone curve** the
  eyedropper adds a point at the brightness clicked.
- PSF Studio has a recipe **RGB with RGB stars**: red, green and blue
  without their stars, and the stars over them with a stretch of their
  own. Choosing it removes the stars with your star removal tool and adds
  the Star stretch.
- PSF Studio's mask brush has an **Opacity**. A stroke painted at 40%
  raises the mask to 40%, evenly along its whole length, so what is behind
  the mask applies at 40% there; with **Erase** it lowers the mask by that
  much. Masks you have already painted are unchanged.
- PSF Studio's **Masks** list now has a row for every mask in the picture,
  not only the shared masks: one for each layer or group with a mask of
  its own, and one for each clipped layer. Select a row to see the mask in
  gray, white where the layer applies. For a clipped layer the canvas
  shows what limits it in full: the mask of the layer beneath, times the
  clipped layer's own mask. Paint with the mask brush while the row is
  selected to change the layer's own mask and watch it change.
- PSF Studio keeps a picture's history. **Undo**, **Redo** and the
  History list reach back through the edits of earlier sessions when you
  open the picture again; before, they started empty each time. The
  history is saved beside the picture, and with it when the picture is
  saved to a PSF Guard server, so it follows the picture to another
  computer.
- PSF Studio runs the processing tools on its own. A moment after a
  change that needs them, such as a tool's setting, a deconvolution or how
  the stars are stretched, the tools run and the picture follows; before,
  nothing changed until you clicked **Run tools**. A run you stop, or one
  that fails, waits for **Run tools** or for the next change. To run only
  when you click, choose **When I click** beside **Runs** under an
  input's tools.
- **Star reduction** in PSF Studio makes stars smaller whichever way they
  are stretched. With the stars stretched as their inputs, raising it made
  them larger on the canvas while exports made them smaller, and at 100%
  every star faded out.
- Opening a target from PSF Guard in PSF Studio no longer downloads its
  channel stacks every time. A picture whose stacks have not changed on
  the server opens at once; when some were rebuilt, only those are
  downloaded; and a new document of a target you have opened before uses
  the stacks already on this computer.
- The stars of red, green and blue in PSF Studio have their stretch
  choice where the stars are. Select a stars input, under **Stars and
  lines**, and choose **Star stretch** (with its **Amount**), **As the
  input**, or **Own** for a stretch of those stars alone; the **RGB
  stars** part has **Star stretch** or **Each input's**. A change to or
  from Star stretch prepares the stars again, which takes a few seconds.
- A picture opened in PSF Studio from files or from a server is fitted to
  its pane. Before, it could open at the place of the picture shown
  before it, partly out of view.
- A pinch on a Mac trackpad zooms PSF Studio's canvas also right after a
  key press. Before, a pinch that followed a key did nothing until the
  pointer moved.
- PSF Studio's **Heal** tool chooses where each stroke copies from: a
  nearby area like the stroke's surroundings, with no star in it. Before,
  a stroke with no source set copied from three brush widths to the right,
  whatever was there. To choose the source yourself, click **Pick a
  point** and then the picture, or Option-click the picture.
- A heal in PSF Studio is matched to its surroundings along the whole
  stroke. Before, one brightness was added to the whole copy, so a long
  stroke, or one across a gradient, met the picture in one place and
  showed as a band elsewhere. A star beside the stroke or beside its
  source no longer shifts the match. Choose **Exact** beside **Copy** for
  a plain copy, as a clone brush makes.
- Select a heal in PSF Studio to change it: **Choose again** picks a new
  source for it, **Pick a point** lets you click the source on the
  picture, and **Matched** or **Exact** changes how it copies. Heals in
  documents you already have look the same until you change them.
- In PSF Studio the mask brush and the Heal tool show the brush as a
  circle at the pointer, so you can see how much a stroke will cover
  before you paint. With a heal source set, a second circle marks where
  the stroke will copy from.
- PSF Studio's brushes have a **Feather** slider beside **Size**: the
  share of the brush's radius over which a stroke's edge fades. Before,
  every stroke faded over the outer 40%. Press `[` or `]` to change Size,
  and Shift with `[` or `]` to change Feather.
- In PSF Studio, **Blur** for a painted mask is available as soon as you
  select the mask brush. Before, the slider appeared only after the first
  stroke.
- PSF Studio has a **Loupe** toggle in the toolbar. While it is on, a
  panel beside the pointer shows the picture's own pixels around it,
  enlarged, with the red, green and blue values of the pixel under the
  pointer, at any zoom. Pixels clipped to white have a red edge and pixels
  clipped to black a blue one.
- PSF Studio's **Clipping** view now draws the picture gray and dim, with
  pixels clipped to white in red and pixels clipped to black in blue.
  Before, it drew magenta and black stripes over the picture in color, and
  did not mark black.
- In PSF Studio, stars given a stretch of their own (**Stretch on their
  own**) are now drawn and exported with it. Before, they kept their
  input's stretch and the step's sliders did nothing.
- PSF Studio's **Export** now waits while reduced or stretched stars are
  being worked out for the last change, and explains why. Before, an export
  started straight after moving **Star reduction** or **Star stretch** could
  write the stars as they were for the earlier setting.
- An output stretch in PSF Studio no longer offers **Layered** and
  **Layered, HDR**, which were never drawn or exported there; a step that
  already uses one explains this. **Add step** no longer lists **Local
  contrast**, which did nothing; **Tone and color** has Texture and
  Clarity.
- In PSF Studio, selecting the **Star stretch** step now shows the stars
  alone with the star stretch applied, so the amount changes the pane.
  Selecting the **Narrowband** step shows the combined picture, where its
  balance is drawn. Before, both showed an input where they changed
  nothing.
- A tool that runs on one layer in PSF Studio now follows its **Opacity**,
  its painted mask and its **Mask by brightness**: the tool's result is
  mixed with the layer as it was before the tool, with no new run. Before,
  the three controls did nothing. A heal of one layer follows its
  **Opacity** too.
- PSF Studio can add **Deconvolution** to an input (**Add deconvolution**
  on the input) and change its settings: star width, passes, amount, noise
  floor and max change. It runs when the tools run.
- **Core compression** and the layered stretches are offered only on an
  input's first Stretch step in PSF Studio, where they are applied. Before,
  core compression set on a later Stretch step was applied before the
  first one.
- In PSF Studio, **Hue** on a layer with no saturation keeps its place
  until Saturation is raised. Choosing a third input for a shared mask
  replaces the one chosen first. The HDR **Headroom** slider stops at half
  a stop, as the toolbar's buttons do. A pane lists a stretch whose
  settings Seiza refuses, in place of drawing the input unstretched without
  a word.
- When the mask brush cannot paint, such as on a layer with a range mask,
  the bar above the canvas explains why. Before, the stroke disappeared.
- A **Star stretch** step is no longer marked “recorded, not drawn yet”
  while the canvas draws it.
- The notes in the corner of a PSF Studio pane are shorter: “To run: Noise
  reduction” for tools that have not run, and “Not drawn: …” for the rest.

- PSF Guard now uses Seiza 0.58. Seiza's stacking output changed, so stacks
  and color previews made before this update are stacked again the next
  time they are needed. When an expanded mosaic is reintegrated, its panel
  backgrounds now match. Processing tools such as RC-Astro now receive the
  few star-core pixels of a stack that lie above full scale at full scale,
  as PixInsight does, so their results are made again too. Update every
  remote worker to this release too: a
  worker running an older PSF Guard is not given stacking work until it is
  updated, though it still runs processing tools.
- **Processing tools** has its own page, **Settings › Processing ›
  Processing tools**, instead of sitting at the bottom of **Stacking**.
  **Reference catalogs** links to it, since the noise model and ONNX
  Runtime are not catalogs.
- When **Processing steps** in **Settings › Performance › Workers** is set
  to **Workers only**, **Processing tools** lists a tool installed only on
  the server, such as the Seiza noise model, as **Not used**, explains why,
  and offers **Open Workers**. Before, it showed **Not installed** however
  many times you clicked **Update**, and a stack that used the model failed
  with a message that told you to download it again. The same applies to a
  tool only a worker has when the setting is **This server only**.
- **Rig setup** has a **Target Scheduler templates** tab. It lists the Target
  Scheduler exposure templates in the rig's database and lets you change
  their gain, offset, binning, readout mode, default exposure, twilight,
  humidity limit, dither interval and Moon avoidance. Before, you had to
  change them in N.I.N.A.
- You can delete a Target Scheduler exposure template that no exposure plan
  uses from **Rig setup › Target Scheduler templates**. The rig's next push
  does not bring it back, other PSF Guard catalogs delete their copy when
  they sync, and the N.I.N.A. Sync plugin deletes it in Target Scheduler at
  its next **Pull planning** once you update the plugin.
- The noise model shows as ready as soon as its download ends. Before, the
  page could keep showing it as not installed until you reopened it.
- A project's color stacks have **Open *target* in PSF Studio** for each
  target there that has channel stacks. The link opens PSF Studio, the separate
  editor for color processing, on the target's newest Studio document, or a
  new one from the target's stacks. PSF Studio must be on the computer you
  browse from: on a Mac, the PSF Guard app includes it, and it also comes on
  its own. It is still experimental.
- The macOS desktop app now includes PSF Studio, and app updates update PSF
  Studio too. **Open in PSF Studio** opens the copy that came with the app;
  you no longer install PSF Studio separately on that Mac.
- PSF Studio also comes on its own, as `PSF.Studio_<version>_aarch64.dmg`
  in each release, for a Mac whose PSF Guard runs on a server. It does not
  update itself yet: install the newer image when a release comes out.
- PSF Studio opens stack files on a computer without PSF Guard. It reads
  each file's channel, registers the channels and extracts their
  backgrounds as PSF Guard does. Processing tools and Gaia color
  calibration still need PSF Guard: Studio lists the tools as still to run,
  and says why the colors are not calibrated.
- PSF Studio connects to PSF Guard servers. Click **PSF Guard** in its top
  bar and enter the server's address; on a server with sign-in, allow the
  code on the **Connect PSF Studio** page that opens in your browser. Studio
  then lists the server's projects, targets and Studio documents and opens
  them, and **Open *target* in PSF Studio** works on servers with sign-in
  too. **API tokens** in Settings lists each connection; **Revoke** signs it
  out. A connection can read, and save Studio documents when your account is
  an editor, and nothing else. It stays while PSF Studio uses it and ends
  after 90 days unused.
- PSF Studio saves its documents to the project a few seconds after you stop
  editing, with the file an external editor saved and, unless you turn off
  **Also save to the project**, its exports. Another computer opens the same
  picture; tool results are computed again there. When two computers save
  the same document, the second keeps its edits and offers **Save as a copy**
  or **Open the newer version**. Quitting PSF Studio saves to the server
  first.
- PSF Studio asks before it adds a server from a link. A link to a server
  that Studio is not connected to opens only after you click **Add and
  open**; Studio connects to that server only then. On a server with
  sign-in, the target opens once you allow the code. Large exports now
  reach the project: Studio no longer stops an upload or a download after
  30 seconds. When Studio is signed out of a server, opening a target says
  so instead of reporting that the target has no channel stacks. A save
  sent again after a lost reply no longer shows a conflict or makes a
  second document.
- PSF Studio fixes:
  - **Open in external editor** no longer writes over a file you edited.
    When that file has changed, Studio writes a new one beside it, and
    **Open again** exports Studio's picture, not the earlier edit. A file
    Studio wrote that no editor saved over is written again rather than
    adding another file.
  - Opening another picture no longer applies an export, an editor's save
    or a queued tool run of the previous picture to it. **Run tools** is
    unavailable while another picture is opening. Clicked while the picture
    reloads after a run, **Run tools** starts once the picture is open.
  - Quitting stops the tools Studio started, and removes the partial store
    a stopped run leaves.
  - An export that fails or is stopped no longer leaves half a file, or
    replaces the file it was saving over: Studio writes a hidden file
    beside it and renames it into place when it is complete.
  - An empty group no longer turns the picture beneath it black. **Add
    above** on a layer in a group keeps the new adjustment in the group, and
    removing a shared mask keeps a mask painted on the layer.
  - An automatic output stretch above another stretch or a Tone step is
    measured from the picture beneath them, not from it with them applied
    twice. The histogram and output stretches follow new samples of the
    whole image.
  - Protected background regions cover the same sky in every channel,
    including one from another camera. With the layered stretch, changing a
    background extraction's strength lists the input under **Run tools**,
    since the stretched picture is made from it. A picture whose strength
    is below 100% lists those inputs once after this update.
  - One Undo step is one slider drag, one click or one request from an
    assistant, and Undo after opening a picture no longer removes inputs
    Studio added.
- A project's stacks page lists its PSF Studio documents, with a preview,
  who saved each one and from which computer, the exports to download,
  **Open in PSF Studio**, and for an editor **Save as a Color setup** and
  **Delete**. PSF Studio sends the preview as it saves, so a document you
  never exported has one too.
- PSF Studio's document list shows how long ago each document was saved and
  from which computer, and warns when another computer saved it in the last
  ten minutes. Click a document to list its earlier revisions and open one.
- Name your PSF Studio documents: click the name in PSF Studio's top bar to
  rename one, or click **Rename** beside it on the project's stacks page. A
  document no longer takes a stack file's hash as its name: it starts with
  the target's name, or “Untitled picture”, and one named by a hash before
  shows as “Untitled picture” until you rename it.
- PSF Studio has a **Picture setup** button under its layer list. Choose it to
  see the whole picture's setup in place of the canvas: the recipes that
  fit your inputs, each input's tools and the parts it goes to, and a card
  for each part with its blend, palette, order and **Remove part**. Every
  change there is an ordinary edit of the layers, which **Undo** reverses.
- Any stretch in PSF Studio can take **Core compression**, which used to be
  part of the Layered, HDR stretch only: it brings a bright core's broad
  glow down before the stretch, so the stretch can show the structure
  inside the core. Set **Amount**, **Threshold** and **Size** under a
  Stretch step.
- PSF Studio can limit a layer, an adjustment or a step by brightness:
  **Mask by brightness** under Mask sets **From**, **To** and **Softness**.
  A layer that shows an input follows its own brightness; an adjustment or
  a step follows the brightness of the picture it changes. Steps on the
  picture with such a mask are drawn now instead of left out.
- PSF Studio draws and exports a picture with any number of layers, masks,
  heals and steps. Before, the canvas and exports left out anything past
  24 layers, 15 painted masks or 8 steps on the picture.
- When a target has no channel stacks yet, PSF Studio says so and offers
  **Build stacks in PSF Guard**, which opens the target's Stacks page,
  instead of failing as it prepares the picture.
- PSF Studio says when a document's stacks were built again since it was
  saved, and asks before opening one whose stacks were registered to
  another frame, where masks and heals may fall in the wrong place.
- `psf-guard studio` reads its token from `PSF_GUARD_TOKEN`, which other
  users of the computer cannot see, before `--token`.
- PSF Studio, the experimental color editor, now runs an input's
  deconvolution before its processing tools, can subtract the continuum
  under Ha, OIII and SII from the R, G and B stacks (using each stack's
  clipping map from PSF Guard), and crops the picture to the area every
  input covers, or to a rectangle drawn with its new Crop tool. Mask
  editing gains a brush size, Erase, Undo stroke and Blur, and a run that
  prepares a picture can be stopped. A progress bar shows the tool that is
  running and how far it has got. Star removal can run on each input alone,
  or after registration on R, G and B together or on the narrowband lines
  together. Continuum subtraction from starless lines no longer stops at
  Seiza's check of star profiles, which only matters when the stars stay.
  **Show › Only** on a layer shows that layer by itself: one
  input in gray, or a group such as R, G, B in color. Studio now draws output
  stretches of the combined picture, with **Linked**, **Each channel** or
  **Luminance** for the channels. Studio resolves a stretch that depends on
  the picture, such as the automatic midtones stretch, from samples of the
  picture at full resolution. PixInsight's histogram transformation is
  among the stretches. **Finish › Add step › Tone and color** has Camera Raw's
  Exposure, Contrast, Highlights, Shadows, Whites, Blacks, Vibrance and
  Saturation. The Final picture and each Finish step show the picture's
  histogram with the share clipped to black and to white. **Export…** on the
  Final picture saves the whole picture at full resolution as a 16-bit TIFF
  or PNG, or a 32-bit FITS or XISF, rendered on the CPU from the stacks'
  32-bit samples so it keeps more precision than the screen.
- In PSF Studio each processing tool, such as BlurXTerminator, is a step of
  its own. You can turn one off, remove it, or move it before or after
  Background extraction with **Move up** and **Move down**, for one
  input or for every input. Documents saved before open with their tools
  split into these steps, and Studio reuses the tool results it already
  has. **Undo** and **Redo**, in the toolbar and the Edit menu (⌘Z and
  ⇧⌘Z), go back through the document's edits. Every input stretch has a
  **Sky floor**, which takes what background extraction leaves to black,
  and **Run tools** during a run queues one more run with your later
  changes. A sharpening step's **Second pass, shifted** runs
  BlurXTerminator again on the image moved by half a tile and averages the
  two, which takes most of the faint grid of tile seams out of a dark sky.
  A tool can also run on one layer (**Run a tool on this**), on the image
  as that layer's steps before it leave it.
- In PSF Studio the steps on the whole picture are adjustment layers: an
  output stretch, Tone and color, Curves, a heal or a tool. **Add step**
  and **Add tool** put one on top of every layer, and you can drag it
  anywhere in the stack to change only the layers beneath it. Its
  visibility, opacity and mask work as for any layer. A star removal adds
  a layer above it, “Stars it took out”, screened over the picture, which
  you can hide, fade or move. Documents with Finish steps open with those
  steps as layers on top, in the same order, so the picture is unchanged.
- In PSF Studio, Option-click with the **Heal** tool sets where the heal
  copies from, and later strokes copy from the same distance. Select
  **Star removal** and heal to fix the starless picture: the heal becomes
  a layer right above it, beneath the stars. Select the **Stars it took
  out** layer and heal to remove or fix a star there alone.
- In PSF Studio a heal is matched to the brightness around it, and the area
  it copies from shows over the canvas. A group can be healed, and a Heal
  layer can have a mask of its own.
- PSF Studio's groups can hold groups, four deep, and a group's layers can
  pass through, each blending straight onto the layers beneath. A group can
  be clipped. A layer behind a shared mask can have a painted mask as well,
  and an adjustment of one layer can be behind a shared mask.
- In PSF Studio a tool layer inside a group runs on the group's layers
  beneath it, and an output stretch with layers above it is worked out from
  the layers beneath it.
- PSF Studio stretches RGB stars on the canvas, so the **Star stretch**
  amount redraws without preparing the store again. It also draws the
  narrowband balance and the green reduction live: turn the balance on and
  move its boosts in the Narrowband step, and add **Green reduction** like
  any other adjustment.
- BlurXTerminator's shifted second pass now measures how far apart its
  seams are and, when it moved by the wrong amount, runs once more moved by
  half of that, which removes more of the seam pattern.
- In an HDR picture, a generalized hyperbolic stretch (GHS) in PSF Studio
  has two HDR settings of its own on an input's first Stretch step.
  **Headroom from** is the brightness where the curve leaves its shape
  for the headroom; set it with the slider or pick it from the picture.
  **Headroom amount** is how far into the headroom the input's brightest
  sample goes, from white (0) to the top of the headroom (1). Until you set
  them the stretch follows the picture's Knee as before.
- PSF Studio has a **History** panel at the bottom of the tree: each edit
  in a few words, such as "Ha: opacity 100% → 60%". Click an edit to go
  back to it; later edits stay until you make a new one.
- **Open in external editor** in PSF Studio's Final picture opens the
  picture as a 16-bit TIFF in its default app, such as Photoshop, and
  brings the edit back when you save it there. The Combined picture lists
  every input's tools in one table.
- A PSF Studio export no longer depends on the canvas. Studio renders the
  document from its store, so you can export as soon as a picture is open,
  whichever row is selected, without waiting for the canvas. When the
  picture lacks something the document asks for, such as a tool that has
  not run or a layer whose file is missing, the export line lists it:
  “Exported M 27.tif, without Noise reduction (not run).”
- An export with an automatic **Output stretch** or with **Texture** may
  differ slightly from earlier exports of the same picture. Studio now
  measures the stretch and the noise over the whole picture; before, it
  measured 64 patches of it. The canvas still measures the patches while
  you edit, and switches to the whole picture's values about a second
  after you stop when the two differ visibly.
- **Run tools** in PSF Studio no longer asks you to wait for the canvas
  before it runs a tool on a layer or on the picture.
- Selecting another row in PSF Studio no longer measures the whole picture
  again. Studio measures a picture once and compares the rows you select
  with that measure, which takes milliseconds.
- A picture with more than eight Output stretches that have layers above
  them no longer keeps PSF Studio sampling without end.
- When the GPU does not return the patches PSF Studio samples the picture
  from, Studio stops after three tries. The activity mark reads **Not up
  to date** with the reason, and a change to the picture samples it again.
  Before, Studio drew the patches again without end and said nothing.
- A PSF Studio export and a picture rendered on the server now list two
  more things the picture is without: a step from a newer PSF Studio that
  this version does not know, and an **Output stretch** set to a layered
  stretch, which is drawn only as an input's Stretch step.
- A PSF Studio picture has a page in PSF Guard. **Open in PSF Guard**
  beside a document under **Stacks** shows the picture's tree in PSF
  Studio's order, the server's render of the row you select, and that row's
  controls. An editor can change what needs no canvas: a step's settings,
  a step or a layer on or off, a layer's opacity and blend, HDR with its
  headroom and knee, the recipe and the palette, the numbers of a mask by
  brightness, and adding or removing a step of the whole picture. **Save**
  writes the next revision, **Discard changes** returns to the saved one,
  and **Export** writes the picture as a file. The crop, healing, painted
  masks, file layers and a tone curve's points stay in PSF Studio.
- PSF Studio says when the server has a newer revision of the open
  picture. The top bar shows who saved it, such as **Changed in PSF Guard
  by ana**, with **Open the newer version**. Studio does not replace the
  open picture by itself.
- PSF Studio and PSF Guard no longer draw the cores of stars and bright
  nebulae as flat white outside HDR. A stretch used to end at the
  brightness that one pixel in a thousand exceeds, and every pixel above it
  was drawn as white. A stretch now keeps its curve up to the picture's
  Knee and rolls off above it, reaching white only at the stack's brightest
  pixel. Sky and nebulosity below the Knee are as bright as before. Tone,
  Star stretch, Star reduction and core compression now have the cores to
  work with. PSF Guard renders its stack previews, color previews and
  copies of your Studio pictures again.
- A Star stretch in PSF Studio has **Preserve highlights**, from 0 to 1,
  which starts at 0.5. The Star stretch alone draws every star brighter
  than a few hundredths of the brightest as white in red, green and blue,
  so bright stars had no color. With **Preserve highlights** the brightest
  stars are held back from white, more at a higher setting, and red, green
  and blue keep their difference in the core. At 0 the stars are drawn as
  before. Near 1 a bright star's glow turns gray.
- Color calibration no longer turns the cores of bright stars white. A
  star's core clips in the frames, so it has no color of its own, and PSF
  Guard rendered it neutral. A clipped core now takes the color of the
  star's own light just outside it. Color previews and PSF Studio pictures
  with color calibration are made again.
- In PSF Studio you can drag one of a layer's or a group's own adjustments
  above or below another to change the order they run in. A line marks
  where the adjustment will go. Before, such an adjustment could only be
  dragged to another layer or out into the stack.
- A Star stretch in PSF Studio has **Keep star color**, off to start with.
  On, PSF Studio finds each star, measures its color from all of its light
  outside the core, and draws the whole star in that one color, with its
  brightness from the brightest of red, green and blue. A star keeps its
  color into the core, a core that clipped in the frames has the star's
  color, and no colored ring shows where a star is wider in one channel
  than in another. Off, each channel is stretched alone, which draws a
  bright star's channels together until its core is white. With it on, the
  stars are worked out again from the whole image when you change the Star
  stretch, which takes a few seconds. Faint stars inside a bright star's
  glow take the bright star's color.
- PSF Studio's picture settings have **Above white**, next to **HDR**,
  with two choices. **Clip**, the default, is what PSF Studio did before:
  where layers that add, an Exposure or another step leave the finished
  picture brighter than white, each of red, green and blue stops at white,
  so a star core that goes past white is pure white. **Roll off**
  compresses brightness above the **Knee** so that it approaches white
  without reaching it, and scales a pixel's three channels alike, so the
  core keeps its color. Roll off also darkens what is between the Knee and
  white a little; a higher Knee changes less of the picture. The canvas,
  exports and PSF Guard's copy of the picture all follow the choice. You
  can set it only in PSF Studio, not on PSF Guard's page for the picture.
- A mask computed from inputs in PSF Studio is now written as pixel math
  that you can read and change. Select the mask: **Pixel math** shows the
  expression that makes it, such as `p = Ha * OIII; p ^ ~p` for the masks
  the Foraxx palettes make. Click the expression, type another, and press
  Return. The mask follows it on the canvas, and so do exports and PSF
  Guard's copy of the picture. The language is close to PixInsight's
  PixelMath: inputs by name (`Ha`, `OIII`, `red`, `ha@stars`), `+ - * /`,
  `^` for a power, `~x` for 1 − x, comparisons, `min`, `max`, `mean`,
  `iif(condition, then, otherwise)`, `rescale(x, low, high)`,
  `mtf(midtones, x)`, and `name = ...;` to name part of it. A mask reads
  eight inputs at most. If the expression cannot be read, a message under
  the field shows what is wrong and at which character, and the mask stays
  as it was. Choosing inputs or a
  shape with the buttons writes the pixel math again as their product.
  The inputs here are read as their own Stretch steps leave them.
- PSF Studio has a **Pixel math** adjustment layer: **Add**, **Adjustment**,
  **Pixel math**. Choose **One for RGB** to write one expression that runs
  for each of red, green and blue, or **Split** to write an expression for
  each channel; each keeps what you wrote in it. The language is the same
  as a mask's pixel math. `r`, `g` and `b` are the picture beneath the
  layer, `t` (or PixelMath's `$T`) is the channel being worked out, and an
  input's name, such as `Ha` or `OIII`, is that input as its own Stretch
  step leaves it. So one layer can write a whole Foraxx mix with **Split**,
  for example Red `m = OIII ^ ~OIII; m * SII + ~m * Ha`, or change what is
  beneath with one expression, for example `t + 0.2 * OIII * ~t`. A new
  layer starts as `t`, which changes nothing. Click an expression, type,
  and press Return; a message under the field shows what is wrong when it
  cannot be read. The layer has an opacity, a painted or shared mask, a
  mask by brightness and **Applies to**, as other adjustments have. It
  reads eight inputs at most. You can change the expressions only in PSF
  Studio, not on PSF Guard's page for the picture.
- PSF Studio shows more clearly how a layer uses a computed mask. A
  layer's mask view has **How this layer uses the mask**, which gives the
  formula, for example "This layer's mask = 1 - (Ha × OIII signal)", and
  the **Strong** or **Weak** choice, so you can switch a layer to the
  inverse of a mask there. The inverse is the layer's setting and is not
  written in the mask's pixel math, so two layers that use one mask, one
  Strong and one Weak, always cover the picture between them. Under
  **Masks** in the left panel, the layers that use a computed mask are
  listed under it, each marked as using the mask or its inverse, where
  they looked like masks of their own before.
- Pixel math in PSF Studio can be written on several lines. Press
  Shift-Return in the editor to start a new line, and the up and down
  arrows to move between lines. The end of a line ends a named part, so
  `p = Ha * OIII` on one line and `p ^ ~p` on the next needs no semicolon;
  semicolons still work. Return still applies the expression.
- PSF Studio asks before it removes a mask that layers use, or a layer
  that other layers are clipped to. The first click on **Remove mask** or
  **Remove** lists the layers affected and what happens to them; click
  **Remove anyway** to go ahead or **Cancel** to keep it. A mask or a layer
  that nothing uses is removed at once, as before.
- PSF Studio's mask controls are reorganized. A computed mask's inspector
  has four numbered groups: **1 · Computed from** (Pixel math, with
  Inputs and Shape as a shortcut that rewrites it), **2 · Adjust** (Reach
  and Smoothing), **3 · Touch up by hand** (the strokes painted so far,
  and whether the brush **Adds** or **Removes**), and **4 · Used by**.
  A layer's **Mask** section names the three kinds of mask and has
  **Computed from inputs** and **By brightness** under their own
  headings. There, **New mask for this layer** adds a computed mask and
  puts the layer behind it; **New mask** under **Masks** in the left
  panel adds one that no layer uses yet. The brush buttons were **Brush
  adds** and **Brush removes**, and the layer's button was **New mask**.
- In PSF Studio, double-click the picture with the Pan tool to zoom to
  100% at the point you clicked. Double-click again to return to the zoom
  and position you had before. The second window does the same.
- PSF Studio's second window has the same icons as the main window's top
  bar for the layout and for **Fit**, **Fill** and **100%**, and icons for
  **Follow selection**, **Final picture** and **Pin**. Hold the pointer
  over an icon to read its name and what it does.
- The **Masks** heading in PSF Studio's left panel has a **New mask**
  button. It adds a mask computed from the picture's first input and
  selects it, so you can write its pixel math before any layer uses it.
  Choose the mask for a layer under that layer's **Mask**.
- In PSF Studio, the mask view of a layer behind a mask computed from
  inputs now shows that mask's **Pixel math**, which you can edit there. A
  note says when the layer uses the inverse of the expression, and when
  other layers share the mask and an edit would change it for all of
  them.
- About 35 of PSF Studio's help texts and tooltips are reworded to say
  what you do and what PSF Studio does, for example "Closes the Crop tool
  without changing the picture's crop. You can also press Escape."
- PSF Studio's top bar shows icons where it had words: **Open**, **PSF
  Guard**, **Fit**, **Fill**, **100%**, **Second window**, **View
  stretch** and **HDR**. Each button does what it did. Hold the pointer
  over an icon to read its name and what it does; a screen reader reads
  the same name.
- Pixel math in PSF Studio, for a mask and for a Pixel math layer, is now
  written in an editor. Click an expression to edit it. The text is
  colored by what each part is: numbers, inputs, `r`, `g`, `b` and `t`,
  functions, and in red any name or character the expression cannot use.
  The left and right arrows, Home and End move the cursor, and Backspace
  and Delete remove text at it. While you type a name, the editor lists
  the functions and inputs that start with it, each with a short
  description. Press Tab to accept the highlighted suggestion, the up and
  down arrows to highlight another, or click any suggestion. Press Return
  to apply the expression, or Esc to cancel. Click in the
  expression to move the cursor there; a click on an expression that is
  not being edited starts the edit at that place. Drag to select text,
  double-click to select a word, or triple-click to select a line. Hold
  Shift with a click or an arrow key to extend the selection. Typing
  replaces the selected text, and Cut, Copy, Paste and Select All work
  on it. While you edit an expression, Undo and Redo apply to its text;
  after you press Return or Esc they apply to the picture again.
- In a mask's **Inputs**, you can choose up to eight inputs. PSF Studio
  multiplies them, as it does two. Before, choosing a third input
  replaced the first.
- A Pixel math layer has **Templates**: expressions to start from, most of
  them what another adjustment does, written out so you can change the
  numbers. They are Exposure, Midtones, Contrast curve, Saturation, White
  balance, Green reduction and Invert, and, when the picture has the
  inputs they read, Foraxx SHO, Foraxx HOO, Ha into red, and OIII into
  green and blue. The Exposure and Saturation templates give exactly what
  those adjustments give, and `l` in an expression is the luminance of
  the picture beneath the layer. Hold the pointer over a template to read what it does;
  click it to write its expressions in place of the ones shown.
- A Pixel math layer has **Result**, with two choices. **As computed**,
  the default, leaves each value as the expression gives it. In an HDR
  picture a value above white is in the headroom; what is above the
  picture's peak, or above white in an SDR picture, is cut there when the
  picture ends. **Rescale** brings a result that leaves that range back
  into it in proportion, as PixelMath's rescale does: PSF Studio measures
  the lowest and highest value the expressions give over the whole
  picture and maps them onto 0 to the peak. A result that only goes above
  the peak is scaled down with black left where it was, and a result
  already within the range is not changed. The measurement reads every
  pixel of the part of the picture that every input covers, so it takes a
  moment after each change to the layer or to what is beneath it (2 to 3
  seconds on a 26-megapixel picture, on the GPU), and the canvas shows the
  result as computed until it is done. The activity list
  shows the measurement and how far it is. Exports and PSF Guard's copy of
  the picture measure before they render.
- On PSF Studio's canvas, a mask computed from inputs now reads an input
  stretched with **Layered** as that stretch draws it, local contrast
  included. Before, the canvas read such an input with the stretch's curve
  alone, so the mask on the canvas differed a little from the mask in an
  export. A Pixel math layer reads inputs the same way. A picture with
  several layers of one input also draws more of them in full: they share
  one stretch on the canvas where each took one of twelve places.
- A Star stretch's **Preserve highlights** and **Keep star color** now
  show in PSF Studio, under the Star stretch's **Amount**. They were added
  to the document earlier but had no controls in the window.
- In PSF Studio, an input viewed before its Stretch step with the view
  stretch set to **None** is now drawn in proportion, up to its brightest
  pixel. Before, white was at the brightness one pixel in a thousand
  exceeds, so every star was above it and all of them were drawn at or
  near white, about 0.99, whatever their real brightness. Now a star a
  third as bright as the brightest reads a third. The sky and nebula are
  much darker in this view than before, because they are far fainter than
  the stars. The other view stretches, and every stretch in the document,
  are unchanged.
- A Star stretch's **Headroom from** and **Headroom amount** now work in an
  SDR picture too, and give bright stars more color. Raise **Headroom
  amount** above 0: each of a star's channels rises above white by its own
  brightness, and PSF Studio then brings the star back under white with
  its channels scaled alike. A blue star's blue stays well above its red,
  where the Star stretch alone draws both near white. Stars brighter than
  **Headroom from** are changed; lower it to include fainter stars. At 0,
  the default, stars are stretched as before. Above 0, the stars are
  worked out again from the whole image when you change the Star stretch,
  which takes a few seconds.
- A color preview always shows why its processing could not start. Before,
  when the server refused a step quickly, for example RC-Astro on a server
  without it, **Apply processing stack** sometimes did nothing and showed
  no reason.
- PSF Studio has snapshots. **Take snapshot**, under **Snapshots** in the
  left pane, keeps the picture and its whole history, with the edits you
  have undone. Click a snapshot to go back to it; Studio keeps what is open
  as a snapshot first, so nothing is lost. Snapshots are kept beside the
  picture, go with it to a PSF Guard server and are part of a workspace
  file. A workspace file that holds snapshots cannot be imported by an
  earlier PSF Studio; one without snapshots still can. An assistant can
  list, take, restore, rename and delete them through the MCP server.
- PSF Studio no longer rebuilds the picture twice a second while a mask
  is selected. Before, selecting a mask after viewing the picture kept
  Studio and the GPU working until you selected another row.
- PSF Studio settles faster after an edit. On a 26-megapixel picture with
  42 stored channels, a change of a Star stretch's Amount settled in about
  2.6 seconds, down from 9, and a change of an input's stretch in 0.65
  seconds, down from 1.4. The stars of red, green and blue now appear
  together instead of one color after another, and the picture no longer
  goes soft while its tiles load again after a Star stretch change.
- PSF Studio redraws faster a picture with smoothed masks, or with a Tone
  and color step that uses Highlights, Shadows, Texture, Clarity or Dehaze,
  a Multiscale HDR step or an HDR to SDR step. On a picture with two
  smoothed masks, a frame at 1:1 went from 39 ms to 23 ms; one of those
  steps now adds about 4 ms to a frame where it added 12. The canvas works
  these out at a half or a quarter of its resolution where they are smooth
  enough, so it can differ slightly from an export, which is unchanged.
- PSF Studio lists the adjustments to add in groups: Tone, Color, HDR and
  More. The web page's list of steps to add is in the same order.
- PSF Studio's export dialog opens in the folder you last exported to.
  Before, exporting a picture opened in the picture's own folder inside
  Studio's data. The first time, it opens in your Pictures folder.
- PSF Studio names a snapshot as you take it: type a name after **Take
  snapshot**, or press Return to keep its number. **Rename** beside each
  snapshot changes its name later.
- The PSF Guard and PSF Studio disk images for macOS open on a window that
  shows how to install: the app beside the Applications folder, with an
  arrow and a line that says to drag one onto the other.
