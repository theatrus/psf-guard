# Unreleased

> Add user-visible changes here as they merge. Before tagging a release, move
> these entries into `vVERSION.md`, adding to that file if it already exists.
> Then reset this file. See [the release guide](../RELEASING.md).

## Changes

- PSF Studio shows **Shown in SDR** only when the picture has HDR enabled
  and the canvas displays it in SDR.
- PSF Studio no longer stops responding for up to a third of a second when
  you select a row in a large picture, and a row you return to is drawn in
  one pass instead of up to three. The histogram and the activity list
  follow an edit sooner, and saving the picture's undo history after an
  edit no longer pauses the window.
- Color calibration through a filter set's or a color sensor's curves now
  converts the camera's colors into the picture's color space, so star and
  nebula colors are closer to what the eye sees: sRGB in PSF Guard's
  previews, Rec. 2020 in PSF Studio. Narrowband stays false color, and a
  calibration without curves is unchanged. One-shot-color previews
  calibrated through their sensor's curves before show as out of date.
  Studio pictures calibrated through curves before are prepared again: by
  PSF Guard when it next renders them, and by PSF Studio when you open
  them, or when you click **Run tools** if automatic runs are off. See
  [Color space](../STACKING_PREVIEWS.md#color-space).
- When no LRGB filters are chosen, or the camera's sensor is not known,
  PSF Guard and PSF Studio now say that the colors stay as the camera
  recorded them, and which setting to choose. The calibration line under a
  color preview, the hint under **LRGB filters**, Studio's problems list
  and the preparation report all show it. `psf-guard studio-sources` now
  finds the sensor from the camera, as PSF Studio does.
- Every color file PSF Studio and PSF Guard write now says which color
  space it is in. TIFF, PNG and JPEG files carry an ICC profile, FITS and
  XISF files a `COLORSPC` keyword, and PSF Guard's color previews the sRGB
  profile. Pictures PSF Guard renders for PSF Studio are now written as
  PSF Studio writes them, in Display P3 rather than sRGB with no profile.
- PSF Studio keeps each layer's color in Rec. 2020, the space it composes
  pictures in, rather than Display P3, so a layer may be any color Rec.
  2020 holds. Colors lose saturation only when the canvas or an export
  maps them to the screen's or the file's space. A palette's red, green
  and blue are now Rec. 2020's. A picture saved before keeps its layers'
  colors, except that a red, green or blue layer of pure red, green or
  blue takes Rec. 2020's, to match the new color calibration. The picture
  is saved in the new form, and earlier PSF Studio releases cannot open
  it after that.
- In PSF Studio, each picture has its own export **Color space**, chosen
  in **Export**, and every format uses it: TIFF, PNG, JPEG, FITS and XISF
  are written in it, and an AVIF holds only its colors. A TIFF, FITS or
  XISF was written in Rec. 2020 before. **Adobe RGB** joins Display P3,
  sRGB and Rec. 2020. The setting that applied to
  every picture under **Settings → Export** is gone, so a picture exports
  in Display P3 until you choose otherwise. See
  [Export a picture](../../studio/README.md#export-a-picture).
- In PSF Studio, **Pick color** under a layer's **Color** opens a color
  field that hatches the colors outside the picture's **Color space** and
  marks your screen's gamut. **Fit output** and **Fit screen** lower the
  layer's color into either. **Gamut** in the top bar (Shift-G) marks the
  pixels that an export or your screen shows less saturated. See
  [Pick a layer's color](../../studio/README.md#pick-a-layers-color).
- PSF Studio can show a picture in the colors its export will have. Click
  **Proof** in the top bar, beside **View stretch**, or press Shift-S. The
  panel also chooses the rendering intent of exports and of your screen:
  **Relative** moves only the colors outside the range, and **Perceptual**
  compresses saturation near its edge, so saturated colors stay apart.
  See [Proof an export's colors](../../studio/README.md#proof-an-exports-colors).
- Color calibration of stacks opened from files now finds the camera's
  sensor from the stack's header. Choose only the LRGB filters. Stacks
  that PSF Guard and PSF Studio build from now on name the camera in their
  header; to add it to an earlier stack, rebuild the stack.
- Set a rig's filters under **Settings › Processing › Calibration › Rigs**,
  and new PSF Studio pictures start their color calibration with them. Stacks
  built from now on also record the filters in their header.
- PSF Studio now calibrates H-alpha, OIII and SII in a picture without red,
  green and blue when you choose its narrowband filters, and so does PSF
  Guard when it renders the picture.
- PSF Studio's button descriptions are a few words each.
- Update checks by PSF Guard and PSF Studio now also send the operating
  system: macOS, Windows or Linux. See
  [App and server updates](../UPDATES.md).
- In PSF Studio, **Undo** and **Redo** again go through every edit of a
  picture that an earlier release saved. Before, Undo stopped at the first
  edit made in that release, and Redo was lost.
- PSF Studio and the PSF Guard server export Studio pictures faster: each
  pixel's color is converted to the file's color space on every core
  instead of one. For a 60-megapixel picture, that step took about six
  seconds before and about one after.
- PSF Studio's **Settings → Colors** has two choices. **New RGB** sets
  whether new red, green and blue layers get Rec. 2020's pure primaries,
  the default, or the primaries of the picture's **Color space**, which
  stay inside it but look less saturated. **Picker** sets whether the
  color picker covers only the colors inside the **Color space**, the
  default, or all of Rec. 2020 with the colors outside it hatched. See
  [Choose the colors Studio offers](../../studio/README.md#choose-the-colors-studio-offers).
- On Windows, PSF Studio's canvas shows Display P3 colors in SDR mode
  when Windows manages color for the display. This has not been checked
  on a Windows display yet.
- When red, green and blue share a layered stretch, a noisy sky now stays
  neutral. In the sky each channel follows the plain mean of the three
  instead of their luminance, which weighs green most and gave the sky a
  green tint where the channels' noise differs. Nebulae and stars look as
  before. Color calibration also matches the three skies again after the
  camera's color matrix. Pictures render again with the change.

- Stacks can be drizzled. Under **Settings → Processing → Stacking →
  Stacking method**, **Drizzle** places each frame's pixels on a grid 1 to
  4 times finer than the reference frame's after the final pass, instead
  of resampling them, and **Drop size** sets each pixel's footprint. It
  helps when frames are dithered by several pixels. Mosaics are drizzled
  too, keeping their matched panel backgrounds and blended seams. Turning
  it on shows stacks built without it as out of date, and their rebuild
  reuses each stack's checkpoint. See
  [Stacking method](../STACKING_PREVIEWS.md#stacking-method).
- PSF Studio offers PSF Guard's stacking choices for the pictures it
  stacks from light frames, with the same labels, help and defaults. On
  the start page and in Setup, choose the **Method** preset, each single
  choice, a **Drizzle**, and **Frame selection**, which leaves out lights
  with few or faint stars, or with elongated or spread-out stars, compared
  with the filter's other lights. Setup lists each light left out and why.
  In Setup, a change applies at the next **Update stacks**. See
  [Choose how a picture is stacked](../../studio/README.md#choose-how-a-picture-is-stacked).
- The stacking choices take less room. In both apps, **Method details**
  holds the single choices of the method, collapsed under a line that
  shows them, while a preset holds. In PSF Studio, **Selection limits**
  does the same for frame selection's limits while a level holds. A
  section is open while its choices are custom, and each app keeps it
  as you last left it.
- PSF Studio's Stretch step has a new kind, **Masked**. It brings the sky
  to the **Background** you set and holds bright stars and cores below
  white, so none of them is clipped. As an input's first stretch
  it works up to the input's brightest sample. A Studio picture on the
  web offers it too. On red, green and blue that are color calibrated
  together it follows their luminance, so a bright star keeps its
  color, and a noisy sky stays neutral. See
  [Hold bright stars and cores below white with a Masked stretch](../../studio/README.md#hold-bright-stars-and-cores-below-white-with-a-masked-stretch).
- PSF Studio has a new recipe, **LRGB with a Masked stretch**, for an
  LRGB picture that keeps the most star color. It starts luminance, red,
  green and blue as Masked and adds a Curves layer for contrast. See
  [Start an LRGB picture with a Masked stretch](../../studio/README.md#start-an-lrgb-picture-with-a-masked-stretch).
- Choosing a recipe in PSF Studio is easier to see and asks first. Each
  recipe is a card you can click anywhere, with a plain description, and
  the recipe in use shows **In use**. After you click a recipe, PSF Studio
  shows what the recipe replaces and waits for **Use this recipe** or
  **Cancel**. The **Recipe** menu above the layers and a Studio picture
  on the web ask the same way. See
  [Choose a recipe](../../studio/README.md#choose-a-recipe).
- PSF Studio has two new recipes for a picture with Ha, OIII and SII:
  **Narrowband with sulfur in gold** and **Narrowband with sulfur in gold
  and RGB stars**. Hydrogen is red, oxygen is teal, and sulfur is added in
  gold where it is bright, so the picture has no green to remove. The
  recipes fit the lines to hydrogen and link the Stretch steps of
  hydrogen and oxygen, so oxygen shows where it is the stronger line and
  hydrogen that fills the frame stays red. They add a **Multiscale HDR**
  step that keeps detail in a bright center, a **Color mixer** step that
  turns oxygen's teal toward blue, and a **Curves** step that keeps the
  gold on the brightest sulfur. The same layers are the new palettes
  **HOO, SII in gold** and **SOO, Ha in gold**. See
  [Add sulfur in gold to a narrowband picture](../../studio/README.md#add-sulfur-in-gold-to-a-narrowband-picture).
- A **Linear fit** step in PSF Studio has a **Fit to** setting: the input
  the group's other inputs are brought to the level of. A step you
  already have keeps fitting to Ha, or to G for red, green and blue. A
  Studio picture on the web shows the setting too. See
  [Bring the inputs of a group to one level](../../studio/README.md#bring-the-inputs-of-a-group-to-one-level).
- PSF Studio has a new **Glow** step, which adds a soft light around the
  bright parts of a picture. **Amount** sets how much light is added,
  **Radius** how far it spreads, and **Black point** how bright a part
  must be to glow. A Studio picture on the web has the step too. See
  [Add a glow around bright nebula](../../studio/README.md#add-a-glow-around-bright-nebula).
- In PSF Studio, a recipe that puts stars in color over a narrowband
  nebula now starts their **Star stretch** at 3, not 5, so the stars of a
  crowded field do not cover the nebula. A picture you already have
  keeps its Star stretch. See
  [Choose a recipe](../../studio/README.md#choose-a-recipe).
- PSF Studio can color a narrowband picture's stars without red, green
  and blue stacks. The new recipe **Narrowband with stars colored from
  Ha and OIII** and the new part **Stars from Ha and OIII** show the stars
  of hydrogen and oxygen in color: red from hydrogen, blue from oxygen
  and green from both. The new palette **HOO, green from both** gives a
  nebula the same colors. See
  [Color a narrowband picture's stars from Ha and OIII](../../studio/README.md#color-a-narrowband-pictures-stars-from-ha-and-oiii).
- PSF Studio has a new recipe, **Narrowband with hydrogen as luminance**,
  and a new part, **Luminance from Ha**, for a narrowband picture with no
  luminance stack. Hydrogen sets most of the brightness and the palette
  sets the color. See
  [Use hydrogen as luminance in a narrowband picture](../../studio/README.md#use-hydrogen-as-luminance-in-a-narrowband-picture).
- PSF Studio leaves out a stack's empty edges: the pixels at 0 around a
  mosaic, in the corners of a rotated field or along a dithered edge
  that other programs write where no frame reached. They no longer count
  as dark sky when a stretch, a background extraction, Linear fit or
  Weighted sum measures the picture, the tools leave them alone, and
  the automatic crop removes them. Select an input's **Stack** row to
  read how much PSF Studio found, and choose **Kept** under **Empty
  edges** if a stack has real pixels at 0 along its edge. A picture you
  prepared earlier from such a stack is marked as needing a run when you
  open it.
- PSF Studio no longer draws a color from only some of its stacks. Where
  one of red, green and blue has no sample, or one of Ha, OIII and SII,
  none of that color's layers is drawn, so the ragged edge of a mosaic is
  black and not teal or red when you set the crop to **Trimmed** or
  **Whole**. Only the stacks that visible layers show count, and a Luminance
  layer is drawn together with the colors beneath it. The canvas, an
  export and PSF Guard's web page follow the same rule.
- PSF Studio has a new crop, **Trimmed**, under **Crop** on the Final
  picture. It removes only the rows and columns where no pixel has every
  stack, so a mosaic keeps its ragged edge. **Auto** is still the crop for
  a clean rectangle with no empty edge. A picture with the **Trimmed**
  crop does not open in an earlier version of PSF Studio.
- PSF Studio can make a super luminance for an LRGB picture. The new
  recipe **LRGB with a super luminance** adds an input named **Super
  luminance**: your luminance, red, green and blue stacks added
  together, each matched to the luminance stack and weighted so the sum
  has the least noise. The new part **Super luminance** shows it as the
  picture's luminance. A picture with red, green and blue and no
  luminance stack gets **RGB with a synthetic luminance**, which adds
  the three colors together the same way. See
  [Use a super luminance in an LRGB picture](../../studio/README.md#use-a-super-luminance-in-an-lrgb-picture).
- PSF Studio can add one thing to a picture without starting it again.
  Under **Add to this picture**, in **Picture setup** and in the
  **Recipe** menu, choices such as **Super luminance**, **RGB stars**,
  **Emission lines** and **Masked stretch with a Curves layer** change
  only what they are for and keep your other parts, layers, masks and
  steps. PSF Studio lists each change before it makes any, marks the
  changes that remove or replace something, and waits for **Make these
  changes**. One undo takes all of them back. A Studio picture on the
  web has the same choices in its **Recipe** dialog. See
  [Add one thing to a picture without starting again](../../studio/README.md#add-one-thing-to-a-picture-without-starting-again).
- A PSF Studio mask computed from inputs can select one color. Select
  the mask, click **Select a color**, and choose a **Hue**, its
  **Width**, and ranges of **Saturation** and **Brightness**. Put a
  layer or an adjustment behind the mask to change only that color, such
  as the blue parts or everything with weak color. The mask reads the
  color of three inputs after their stretches, not of the finished
  picture. Pixel math gains `hue`, `saturation`, `near_hue` and `within`
  for writing such a mask by hand. See
  [Limit a layer to one color with a mask](../../studio/README.md#limit-a-layer-to-one-color-with-a-mask).
- A PSF Studio mask computed from inputs can be grown or shrunk by up to
  32 pixels with **Grow by**, before it is smoothed. A mask of an
  input's removed stars, grown and smoothed, covers the stars and their
  halos. See
  [Grow or shrink a mask](../../studio/README.md#grow-or-shrink-a-mask).
- PSF Studio can make a synthetic luminance for a narrowband picture.
  The new recipes **Narrowband with a synthetic luminance** and
  **Narrowband with a synthetic luminance and RGB stars** add an input
  named **Synthetic luminance**: Ha, OIII and SII added together, each
  at a weight PSF Studio measures from its signal and noise, or at a
  weight you set. The new part **Synthetic luminance** shows it. Gas
  that shines only in oxygen or sulfur stays bright, where hydrogen as
  luminance darkens it. See
  [Make a synthetic luminance for a narrowband picture](../../studio/README.md#make-a-synthetic-luminance-for-a-narrowband-picture).
- PSF Studio has a new recipe, **RGB with a narrowband core**, for a
  color picture whose bright center has no detail left. Hydrogen and
  oxygen show only in the center, behind a mask made from where the color
  picture is near white. See
  [Fill a burnt-out center from narrowband](../../studio/README.md#fill-a-burnt-out-center-from-narrowband).
- PSF Studio has a new step, **Black point**, for one layer or for the
  picture. It makes the dark parts black, so a layer adds only its bright
  parts. See
  [Set a layer's black point](../../studio/README.md#set-a-layers-black-point).
- A layer's **Blend** menu in PSF Studio has two new blends, **soft
  light** and **overlay**, which add contrast from the layer. See
  [Add contrast with the soft light and overlay blends](../../studio/README.md#add-contrast-with-the-soft-light-and-overlay-blends).
- PSF Studio now draws the stretch of a group of layers set to
  **Stretch**: **After combining**. Before, the canvas and an exported
  file left the group's stretch out. An input with no Stretch step under
  an Output stretch is no longer drawn with the View stretch as well, so
  the canvas matches the exported file.
- PSF Studio can link the first Stretch steps of inputs: under **Link
  with**, choose the inputs to stretch together. Linked stretches are
  worked out from those inputs as one image and share their settings, so
  an input that is brighter everywhere, such as hydrogen in a frame it
  fills, stays brighter. See
  [Link the stretches of inputs](../../studio/README.md#link-the-stretches-of-inputs).
- Under the histogram of a color picture, PSF Studio shows **Bright**: the
  share of pixels with a channel above 0.8 and none at white. A pixel that
  bright has little room left for color, so a large share means the
  colored parts are stretched too bright.
- A Star removal step in PSF Studio has a new choice, **Removes stars**:
  **Before the stretch** or **After the stretch**. After the stretch,
  the tool reads the layers as you see them, and the stars go back with
  the screen blend exactly as they were, so they need no matching. See
  [Remove stars after the stretch](../../studio/README.md#remove-stars-after-the-stretch).
- The stars a Star removal layer takes out of a stretched picture in PSF
  Studio now go back exactly. Before, they came back a little dimmer
  wherever the picture was not black. A Star removal layer you already
  ran runs once more.
- PSF Studio's **Narrowband with sulfur in gold** recipes now start with
  a neutral sky. Before, the sky was red in every frame, even where
  there was no hydrogen. The **OIII as teal** layer no longer starts with
  a Black point. See
  [Make the sky red or neutral](../../studio/README.md#make-the-sky-red-or-neutral).
- A **Linear fit** step in PSF Studio now brings each input's sky to the
  level of the sky of the input it is fitted to. Before, an input that
  is nearly empty, such as oxygen, could end with its sky above the sky
  of an input that fills the frame, such as hydrogen. A picture with a
  Linear fit is fitted again the next time its tools run.
- PSF Studio can give a bright core a second, gentler stretch. Under
  **Add to this picture**, choose **Second stretch for a bright core**:
  a new layer stretches the luminance a second time and a soft mask
  shows it only in the core, so a galaxy's core or the middle of a
  bright nebula keeps its detail. **Match at the edge** on that layer
  then sets the stretch so the join does not show as a ring. See
  [Give a bright core a second stretch](../../studio/README.md#give-a-bright-core-a-second-stretch).
- A layer or group in PSF Studio that has an Output stretch of its own
  has a new choice, **Input shown**: **After stretch** or **Before
  stretch**. With **Before stretch**, the layer's own stretch is the
  only one it has, so one input can be stretched in two ways on two
  layers.
- When you select one of a layer's own steps in PSF Studio, the pane
  now shows all of the layer, without its mask. An Output stretch of a
  masked layer is now worked out from all of the layer; before, it was
  worked out from the layer with the masked area black, which made the
  stretch too strong. A picture with such a layer can look different
  after this update.
- PSF Studio is smoother with a Layered or Layered, HDR stretch on a
  large picture: panning, zooming and selecting a layer or a mask no
  longer lag when two panes are open.
- A **Tone and color** step in PSF Studio has two new sliders, **Texture
  scale** and **Clarity scale**, which set how large the detail is that
  **Texture** and **Clarity** change, such as fine dust lanes or broad
  clouds. They start at the sizes used before, so your pictures stay
  the same. See
  [Add contrast to detail of one size](../../studio/README.md#add-contrast-to-detail-of-one-size).
- A new **Layered** or **Layered, HDR** stretch in PSF Studio and PSF
  Guard draws faint nebulae and galaxies brighter when they fill the
  frame. The new **Faint light** slider sets how much: it starts at 0.5
  for a new stretch, and at 0 in pictures you already have, so they stay
  the same. Frames that are mostly sky change little.
- PSF Studio can make a mask of a galaxy, nebula or cluster from a
  catalog. Click **From catalog** under **Masks**, then choose which
  objects the mask covers. **Add catalog objects** in a Background
  extraction step protects the same objects. See
  [Make a mask of a galaxy, nebula or cluster](../../studio/README.md#make-a-mask-of-a-galaxy-nebula-or-cluster).
- PSF Studio can fill a saturated core from a stack of shorter exposures
  of the same filter. See
  [Fill a saturated core from short exposures](../../studio/README.md#fill-a-saturated-core-from-short-exposures).
- Two new steps in PSF Studio and on the web: **Color noise reduction**
  takes colored speckle out of the sky, and **Local histogram
  equalization** brings out detail in a part that looks flat. See
  [Remove colored speckle from the sky](../../studio/README.md#remove-colored-speckle-from-the-sky)
  and
  [Bring out flat detail](../../studio/README.md#bring-out-flat-detail-with-local-histogram-equalization).
- PSF Studio can export a smaller copy of a picture, such as one to post
  on the web. Choose a **Size** in the **Export** section.
- PSF Studio has a new choice under **Add to this picture**, **Less color
  fringing on stars**, and a new **Deepen** template for pixel math,
  which darkens dust lanes and adds depth.
- A **Multiscale HDR** step in PSF Studio can bring out dark nebulae and
  dust lanes: beside **Areas**, choose **Dark structure**. A new step
  still starts on **Bright**. See
  [Bring out dark nebulae and dust lanes](../../studio/README.md#bring-out-dark-nebulae-and-dust-lanes).
- PSF Studio can show where a stack has real light and where it has only
  noise. Click **Signal to noise** in the top bar (Shift-N) to color the
  picture by it. See
  [Show the signal to noise](../../studio/README.md#show-the-signal-to-noise).
- In PSF Studio, the panel on the right is easier to read. Its controls
  line up, related controls are grouped together, and a bright edge marks
  the buttons that do something, such as **Export…**. A bar at the bottom
  has the buttons that move, copy or remove the selected row. The trash
  can asks before it removes anything.
- PSF Studio's Settings, start page, stacking page and **Picture setup**
  have the same look: each part has a card of its own, and settings and
  tables line up. To leave a filter out of a new picture, click
  **Stacked** in its row. The trash can beside a folder or file takes it
  off the list and deletes nothing.
- In PSF Studio, **Settings for** on a step of the inputs replaces **Own
  settings**. Choose **All inputs** to change them together, or one input
  to change it by itself.
- In PSF Studio, you can change the opacity, blend and mask of the stars
  that a **Star removal** layer adds back.
- The loupe in PSF Studio warns you when a pixel's color is out of the
  picture's **Color space** or out of your screen's gamut. Click **Loupe
  numbers** (Shift-L) to also show brightness, hue, saturation, CIE
  coordinates, and each stack's value and signal to noise. The histogram
  also shows whether the sky is neutral or leans to a color. See
  [Read a pixel's numbers](../../studio/README.md#read-a-pixels-numbers).
