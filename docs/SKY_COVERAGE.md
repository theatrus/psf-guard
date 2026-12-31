# Sky coverage

The **Sky** view draws everything your catalogs have pointed at on one map of
the whole sky, and lets you replay the nights that built it. It reads every
registered database at once, like the Library.

![The Sky view: stat band, filter chips, and the all-sky map with constellations and fields](sky-coverage.jpg)

## The map

An Aitoff projection of the celestial sphere, east to the left as on a star
chart. Switch between **Equatorial** (right ascension and declination, with
the galactic plane dashed) and **Galactic** (galactic longitude and latitude,
with the celestial equator dashed). The ecliptic is the dotted gold line. A
soft band marks the Milky Way.

![The same sky in galactic coordinates](sky-coverage-galactic.jpg)

Each target is drawn as its field on the sky, colored by the mix of filters
that went into it and brighter the more hours it has. Hover a field for its
card: rig, project, coordinates, hours per filter, a sparkline of hours per
night, frames, nights, first and last night, where the field size came from,
and which stack preview is shown. Click it to open the target in **Images**.

![Hovering a field: the target card with hours per filter and a sparkline of nights](sky-coverage-card.jpg)

Behind the fields sit every star to magnitude 5.5, and the constellation
figures and names, which the **Constellations** switch hides.

**Flat** is the sky seen from inside the sphere, showing the whole sky at once
initially; **Globe** is the same sphere seen from outside. In both views, drag
to rotate the sky in any direction at any zoom level. The projection stays
centered on wherever you rotate it, keeping distortion lowest at the center of
the view. Scroll to zoom around the center of the view. The corner buttons step
the zoom or reset to the full sky, and double-clicking resets the view as well.
The page remembers its frame, shape, orientation, zoom, and filters for the
browser session, so returning from Images restores the same view.

![The globe, turned toward Cygnus and the pole](sky-coverage-globe.jpg)

Zoomed in past 3×, each field with a stack preview shows the image itself
inside its outline (**Stacks when zoomed**): the latest color stack of the
target when one exists, or the mono stack with the most integration. A preview
is placed by its reference frame's plate solution when the astrometry cache has
one, carried through the stack's own orientation, so it aligns with the actual
pixels; without a solve, it is placed using the planned rotation (north up and
east left), which can be flipped.

![Zoomed in on the Iris Nebula: the color stack drawn inside its solved outline](sky-coverage-zoomed.jpg)

## Choose the stack on top

When several stacks cover the middle of the map, such as one target taken with
two telescopes, **Stack on top** lists them in the map's corner. Click a stack to
draw it over the others. Pointing at or clicking the place where they overlap
then selects that target. The page remembers your choice for the browser session.

## Show a finished picture

Add a picture you have processed to its project, and the Sky draws it over the
project's stacks:

1. Open the project's **Stacks** page, or the page of a
   [fused project](STACKING_PREVIEWS.md#fuse-projects-of-several-rigs).
2. Under **Finished pictures**, click **Add picture** and choose a JPEG, PNG
   or TIFF file of up to 4 GB. To use a picture saved from PSF Studio, click
   **Use as finished picture** beside it under **PSF Studio documents**.
3. PSF Guard matches the picture's stars to the star catalog to find its place
   on the sky. The picture may be cropped, resized, turned or mirrored. The
   job line shows the progress.
4. Click **Show on Sky**.

Finding the place needs the star catalog and the blind index under
**Settings → Storage & backups → Reference catalogs**. If the place is not
found, which a picture without stars never allows, click **Place by hand**:
drag the picture onto the project's stacks, and set its width, turn and
**Mirrored**. **Adjust place** changes a place that was found.

Zoomed in past 3×, the Sky draws the picture once for the whole project. The
stacks of fields whose middle is under the picture are hidden; the project's
other stacks stay. A project can have several pictures, and the newest is on
top. Clear **Finished pictures** above the map to see the stacks again.

- A fused project's picture stands for the stacks of all its rigs' projects.
- The picture is hidden when the rig, filter and night choices leave none of
  its project's targets on the map.
- When the timeline ends before the day the picture was added, the map shows
  the stacks.
- Hours, frames and sky area do not include the picture.

**Replace** puts another file in the picture's place, and **Update** copies
the newest revision of a PSF Studio picture. Saving that picture again does
not change the Sky: a notice under **Finished pictures** shows that a newer
revision exists until you click **Update**. PSF Guard keeps the original file, which
**Download** gives back, in the `finished-pictures` folder beside the database
registry. **Remove** deletes PSF Guard's copy. Deleting a project leaves its
pictures in that folder, where no page lists them. A [full
backup](BACKUPS.md#finished-pictures) contains the images the Sky shows,
without the original files.

## Field sizes

The field size comes from the best source at hand:

- **from a plate solve** when PSF Guard has solved one of the target's
  frames: the solved footprint is drawn as it was measured;
- **from the frame header** otherwise: the sensor size and focal length in
  one frame's FITS header per capture profile, turned by the rotation the
  scheduler planned for the target;
- a dot when neither is available.

## Filters and counts

Chips turn rigs and filters on and off, and **Accepted frames only** counts
graded-in frames alone. Every number on the page follows the same cut: the
stat band, the fields, their cards, and the timeline.

The stat band gives integration hours, frames, targets, nights, the sky area
covered (the area of sky the shown fields reach, with overlaps counted once,
to a twentieth of a degree, and beneath it the fields added together when
that is more), the pixels on sky (each covered patch counted at the finest
plate scale of any field that reached it, so a long focal length earns more
per square degree), the
longest night (the most one rig captured in one night, and which rig), and
the target with the most hours.

## The timeline

![One lane per rig, an all-rigs total on top, month ticks, and the Moon row](sky-coverage-timeline.png)

Under the map, one lane per rig shows the integration of every night as a bar
stacked by filter, with month ticks below and a Moon row whose brightness is
the Moon's illumination that night. With more than one rig, an **All rigs**
lane on top sums them. The slider spans the nights the selected rigs and
filters captured on and has two thumbs: the right one shows the map as it
stood at the end of a night, the left one sets where the story starts, and
the year chips under it jump the start to January of a year. Press play to replay from the start thumb: fields appear as their first frames
arrive and brighten as hours accumulate. The summary band shows "from" and
"as of" while the range is narrowed.

A night is the civil date it began on. Each catalog's day is split at its
quietest hour, the middle of the longest stretch of the UTC day in which it
never captured anything, so an evening and the small hours that follow it
share one night whatever the site's longitude, and a rig east of Greenwich
that images across noon UTC is not cut in two. The response reports the
split it chose.

## Live

With Director on, the **Live** chip in the controls (or **Show the rigs on
the sky** on the Rigs page) draws each rig reporting to Director at its current
pointing on the map: a green ring while exposing, gold for other activity,
dashed gray with "(quiet)" when it stops reporting, or "(old report)" when it is
connected but its last status is over ten minutes old. A dotted ring labeled
"at target" sits on the rig's target rather than a reported mount position.
When you zoom in, each rig's name sits outside the images. When the images fill
the map, the names are along its bottom edge.
Saved pictures omit live rigs. A list beside the map shows each rig, whether it
is online, and its reported activity; choosing a rig centers and zooms the map
on it. Each rig's card, with its plans for tonight, is on **Rigs › Live**,
and its upcoming nights are on **Rigs › Nights**. The list links to the Rigs
page, and the header's **Rigs** button opens it. A rig is placed from the mount position its plugin reports, or at its
target when mount coordinates are unavailable; see the status payload in
[DIRECTOR.md](DIRECTOR.md). The toggle state is stored in the URL (`live=1`).

## Saving a picture

![The saved poster: title, span, numbers, and the map](sky-coverage-poster.jpg)

**Save PNG** renders the map at twice its on-screen size, as shown and as
zoomed, with the title and the numbers above it, for a wallpaper or a post.
The button is a browser feature and is not offered in the desktop app.

## Where the numbers come from

`GET /api/db/{db}/sky/coverage` returns, for one database, every target with
its coordinates in degrees, per-filter frame and second totals, the nights it
was shot, and its footprint; every (night, target, filter) row; the filters
seen; and the totals. Seconds come from each frame's recorded exposure. A
target with a finished stack also carries `preview`: the preview URL, the
pixel grid it covers, whether it is color or one filter, and a TAN solution
on that grid when the reference frame was solved.

## Third-party data

The constellation figures, constellation names, and stars to magnitude 5.5
drawn behind the fields come from the d3-celestial data set, Copyright (c) 2015,
Olaf Frohn, under the BSD 3-Clause License. The notice ships with the
frontend source in `static/src/data/d3-celestial-LICENSE.txt`.
