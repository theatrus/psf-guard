//! The nebulae, galaxies and clusters on a picture, from Seiza's object
//! catalog and the picture's plate solve: what a mask of an object covers
//! ([`crate::studio::ObjectMask`]), and what a background extraction can
//! be kept off.

// Without `calibration` there is no plate solve to find objects with: a
// document's own are read and drawn.
#![cfg_attr(not(feature = "calibration"), allow(dead_code))]

#[cfg(feature = "calibration")]
use crate::calibration::{read_solve, FirstStack, GaiaSource, KeptSolve, SkyLayout};
use seiza_background::ProtectedRegion;
use serde::{Deserialize, Serialize};
#[cfg(feature = "calibration")]
use std::path::Path;

/// The smallest object listed, as the longer half-axis in pixels.
const SMALLEST_RADIUS: f64 = 6.0;

/// The corners an ellipse becomes as a region kept out of a background.
const REGION_CORNERS: usize = 48;

/// The share of the picture's shorter side an object spans, at least,
/// to be worth keeping out of a background: a smaller one is already left
/// out of the samples as a star is.
const REGION_SPAN: f64 = 1.0 / 12.0;

/// The share of the picture an outline may cover, and the places along
/// each side of the picture where that is tested.
const MOST_COVERED: f64 = 0.7;
const GRID: usize = 40;

/// The cells along the longer side of an outline's box when it is
/// covered with discs.
const DISC_CELLS: usize = 160;

/// The most discs that cover one outline.
const MOST_DISCS: usize = 240;

/// An object of the catalog on a picture, in the picture's pixels, with a
/// pixel's center on a whole number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyObject {
    /// The catalog's identifier, or the name when it has none.
    pub id: String,
    /// The catalog's name, such as `M 42`.
    pub name: String,
    /// What people call it, such as `Orion Nebula`. Often empty.
    #[serde(default)]
    pub common_name: String,
    /// What it is: `galaxy`, `nebula` and so on, as Seiza's catalog says.
    pub kind: String,
    pub center: [f32; 2],
    /// The half-axes of the ellipse the catalog's size gives.
    pub radii: [f32; 2],
    /// The angle of the first half-axis from the picture's x axis, in
    /// radians, turning from x toward y.
    pub rotation: f32,
    /// The catalog's outlines of the object, each a closed line. Empty for
    /// most objects, which are the ellipse.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outlines: Vec<Vec<[f32; 2]>>,
    /// The outlines as a mask draws them ([`covering_discs`]): each a
    /// center and a radius. Filled in by [`Self::for_mask`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discs: Vec<[f32; 3]>,
}

impl SkyObject {
    /// The object as a mask keeps it: its outlines as the discs that cover
    /// them, which are drawn each time the picture is.
    pub fn for_mask(&self) -> Self {
        // Without outlines the object is its ellipse, or the discs it
        // came with: a depth plane's.
        if self.outlines.is_empty() {
            return self.clone();
        }
        Self {
            outlines: Vec::new(),
            discs: covering_discs(&self.outlines),
            ..self.clone()
        }
    }

    /// The object's name as a person reads it.
    pub fn label(&self) -> String {
        match (self.name.is_empty(), self.common_name.is_empty()) {
            (_, true) => self.name.clone(),
            (true, false) => self.common_name.clone(),
            (false, false) => format!("{} · {}", self.name, self.common_name),
        }
    }

    /// Whether the point is inside the object's ellipse.
    fn contains(&self, [x, y]: [f64; 2]) -> bool {
        let (sin, cos) = f64::from(self.rotation).sin_cos();
        let (dx, dy) = (x - f64::from(self.center[0]), y - f64::from(self.center[1]));
        let u = (dx * cos + dy * sin) / f64::from(self.radii[0]).max(1.0e-3);
        let v = (dy * cos - dx * sin) / f64::from(self.radii[1]).max(1.0e-3);
        u * u + v * v <= 1.0
    }

    /// Whether the object is worth listing for a picture `width` by
    /// `height` pixels: large enough to see, with part of it on the
    /// picture, and not a cloud that covers the whole of it.
    fn suits(&self, width: usize, height: usize) -> bool {
        let finite = self
            .center
            .iter()
            .chain(&self.radii)
            .chain([&self.rotation])
            .all(|value| value.is_finite());
        let (w, h) = (width as f64, height as f64);
        let longest = f64::from(self.radii[0].max(self.radii[1]));
        let [x, y] = self.center.map(f64::from);
        finite
            && self.radii.iter().all(|radius| *radius > 0.0)
            && longest >= SMALLEST_RADIUS
            && x + longest >= 0.0
            && x - longest <= w
            && y + longest >= 0.0
            && y - longest <= h
            && ![[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
                .into_iter()
                .all(|corner| self.contains(corner))
    }

    /// The object as regions a background extraction keeps out of its
    /// samples, as fractions of a picture `width` by `height` pixels. None
    /// for an object too small to bend a background.
    pub fn protected_regions(&self, width: usize, height: usize) -> Vec<ProtectedRegion> {
        let span = 2.0 * f64::from(self.radii[0].max(self.radii[1]));
        if span < REGION_SPAN * width.min(height) as f64 {
            return Vec::new();
        }
        let region =
            |points: &[[f64; 2]]| ProtectedRegion::polygon_from_pixels(points, width, height).ok();
        let outlined: Vec<ProtectedRegion> = self
            .outlines
            .iter()
            .filter_map(|outline| {
                region(
                    &outline
                        .iter()
                        .map(|at| at.map(f64::from))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        if !outlined.is_empty() {
            return outlined;
        }
        let (sin, cos) = f64::from(self.rotation).sin_cos();
        let corners: Vec<[f64; 2]> = (0..REGION_CORNERS)
            .map(|at| {
                let angle = std::f64::consts::TAU * at as f64 / REGION_CORNERS as f64;
                let u = f64::from(self.radii[0]) * angle.cos();
                let v = f64::from(self.radii[1]) * angle.sin();
                [
                    f64::from(self.center[0]) + u * cos - v * sin,
                    f64::from(self.center[1]) + u * sin + v * cos,
                ]
            })
            .collect();
        region(&corners).into_iter().collect()
    }
}

/// Whether the catalog's `kind` has an extent to mask.
fn is_extended(kind: &str) -> bool {
    matches!(
        kind,
        "galaxy"
            | "open-cluster"
            | "globular-cluster"
            | "nebula"
            | "planetary-nebula"
            | "hii-region"
            | "supernova-remnant"
            | "dark-nebula"
            | "cluster-nebula"
    )
}

/// The half-axes and the angle of an object's ellipse. The catalog gives
/// some objects two half-axes and no angle; those are a circle of the same
/// area, which is right whichever way the object lies.
fn ellipse(major: f64, minor: f64, angle: Option<f64>) -> ([f32; 2], f32) {
    match angle {
        Some(degrees) if minor > 0.0 => ([major as f32, minor as f32], degrees.to_radians() as f32),
        _ => {
            let radius = if minor > 0.0 {
                (major * minor).sqrt()
            } else {
                major
            };
            ([radius as f32; 2], 0.0)
        }
    }
}

/// The objects that suit a picture, the largest first.
fn listed(mut objects: Vec<SkyObject>, width: usize, height: usize) -> Vec<SkyObject> {
    objects.retain(|object| is_extended(&object.kind) && object.suits(width, height));
    objects.sort_by(|a, b| {
        let area = |object: &SkyObject| object.radii[0] * object.radii[1];
        area(b)
            .total_cmp(&area(a))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut seen = std::collections::HashSet::new();
    objects.retain(|object| seen.insert(object.id.clone()));
    objects
}

/// A plate solution, as Seiza keeps one.
#[cfg(feature = "calibration")]
pub use seiza::Wcs;

#[cfg(feature = "calibration")]
/// The plate solution of a picture `width` by `height` pixels, from the
/// plate solve `sources_folder` keeps for the picture's first stack. The
/// error says what is missing, in words for a person.
pub fn picture_wcs(
    sources_folder: &Path,
    width: usize,
    height: usize,
) -> Result<seiza::Wcs, String> {
    let first = FirstStack::read(sources_folder)?;
    let layout = first
        .layout
        .as_ref()
        .ok_or("the first stack records no sky layout")?;
    if (layout.output_width, layout.output_height) != (width, height) {
        return Err("the first stack's sky layout does not match the picture's pixels".into());
    }
    read_solve::<KeptSolve>(sources_folder, &first.identity)
        .ok_or("the first stack has no plate solve")?
        .on_stack(layout)
}

#[cfg(feature = "calibration")]
/// `wcs` for the part of the picture that begins at pixel `x`, `y`: the
/// same sky, with pixels counted from there.
pub fn wcs_of_part(wcs: &seiza::Wcs, x: f64, y: f64) -> seiza::Wcs {
    let mut part = wcs.clone();
    // The distortion polynomials count from the reference pixel, which
    // moves with the pixels.
    part.crpix = (wcs.crpix.0 - x, wcs.crpix.1 - y);
    part
}

#[cfg(feature = "calibration")]
/// `wcs` for the same picture made `factor` times smaller, each of its
/// pixels the mean of a square of `factor` by `factor` pixels of the
/// picture `wcs` solves. The distortion polynomials are kept.
pub fn wcs_of_smaller(wcs: &seiza::Wcs, factor: f64) -> seiza::Wcs {
    let mut smaller = wcs.clone();
    // The center of a smaller pixel lies between the pixels it is made of.
    let shift = (factor - 1.0) / 2.0;
    smaller.crpix = (
        (wcs.crpix.0 - shift) / factor,
        (wcs.crpix.1 - shift) / factor,
    );
    smaller.cd = wcs.cd.map(|row| row.map(|value| value * factor));
    if let Some(sip) = smaller.sip.as_mut() {
        // A polynomial's term of order n gives picture pixels from picture
        // pixels to the nth power.
        let scaled = |values: &mut [f64], terms: Vec<(u8, u8)>| {
            for (value, (p, q)) in values.iter_mut().zip(terms) {
                *value *= factor.powi(i32::from(p) + i32::from(q) - 1);
            }
        };
        scaled(&mut sip.a, seiza::wcs::Sip::forward_terms(sip.order));
        scaled(&mut sip.b, seiza::wcs::Sip::forward_terms(sip.order));
        scaled(&mut sip.ap, seiza::wcs::Sip::inverse_terms(sip.order));
        scaled(&mut sip.bp, seiza::wcs::Sip::inverse_terms(sip.order));
    }
    smaller
}

#[cfg(feature = "calibration")]
/// The objects of the catalog on a picture `width` by `height` pixels, the
/// largest first.
///
/// They are placed by the plate solve `sources_folder` keeps for the
/// picture's first stack. The catalog is Seiza's, `objects.bin`, where
/// `catalogs` says; without it, the objects PSF Guard's server listed with
/// its solve are used. The error says what is missing, in words for a
/// person.
pub fn objects_on(
    sources_folder: &Path,
    width: usize,
    height: usize,
    catalogs: &GaiaSource,
) -> Result<Vec<SkyObject>, String> {
    let first = FirstStack::read(sources_folder)?;
    let layout = first
        .layout
        .as_ref()
        .ok_or("the first stack records no sky layout")?;
    if (layout.output_width, layout.output_height) != (width, height) {
        return Err("the first stack's sky layout does not match the picture's pixels".into());
    }
    let solve = read_solve::<KeptSolve>(sources_folder, &first.identity)
        .ok_or("the first stack has no plate solve")?;
    let wcs = solve.on_stack(layout)?;
    match seiza::data_paths::objects(catalogs.given()) {
        Ok(path) => Ok(listed(
            catalog_objects(&path, &wcs, (width, height))?,
            width,
            height,
        )),
        Err(_) => {
            let served = read_solve::<ServedObjects>(sources_folder, &first.identity)
                .map(|solve| solve.objects)
                .unwrap_or_default();
            if served.is_empty() {
                return Err("the object catalog (objects.bin) is not installed".into());
            }
            // A server solves the reference frame.
            let layout = (!solve.of_stack).then_some(layout);
            let objects = served
                .into_iter()
                .map(|object| object.placed(layout, (width, height)))
                .collect();
            Ok(listed(objects, width, height))
        }
    }
}

#[cfg(feature = "calibration")]
/// The objects of the catalog at `path` in the field `wcs` solves.
fn catalog_objects(
    path: &Path,
    wcs: &seiza::Wcs,
    (width, height): (usize, usize),
) -> Result<Vec<SkyObject>, String> {
    let catalog = seiza::objects::ObjectCatalog::open(path).map_err(|error| {
        format!(
            "the object catalog {} could not be read: {error}",
            path.display()
        )
    })?;
    let size = |extent: usize| u32::try_from(extent).map_err(|error| error.to_string());
    let found = seiza::field_objects::catalog_objects(
        &catalog,
        wcs,
        (size(width)?, size(height)?),
        None,
        false,
    )?;
    Ok(found
        .into_iter()
        .map(|object| {
            let (radii, rotation) =
                ellipse(object.semi_major_px, object.semi_minor_px, object.angle_deg);
            SkyObject {
                id: object.stable_id.unwrap_or_else(|| object.name.clone()),
                name: object.name,
                common_name: object.common_name,
                kind: object.kind.to_string(),
                center: [object.x as f32, object.y as f32],
                radii,
                rotation,
                outlines: one_outline(
                    object
                        .outlines
                        .into_iter()
                        // An estimate is no better than the ellipse.
                        .filter(|outline| matches!(outline.quality.as_str(), "catalog" | "curated"))
                        .map(|outline| {
                            outline
                                .contours
                                .into_iter()
                                .filter(|contour| contour.closed && contour.points.len() >= 3)
                                .map(|contour| {
                                    contour
                                        .points
                                        .into_iter()
                                        .map(|(x, y)| [x as f32, y as f32])
                                        .collect()
                                })
                                .collect()
                        }),
                    width,
                    height,
                ),
                discs: Vec::new(),
            }
        })
        .collect())
}

#[cfg(feature = "calibration")]
/// What [`objects_on`] reads of a solve PSF Guard's server answered.
#[derive(Deserialize)]
struct ServedObjects {
    #[serde(default)]
    objects: Vec<ServedObject>,
}

#[cfg(feature = "calibration")]
/// One object of a server's solve, in the solved frame's pixels.
#[derive(Deserialize)]
struct ServedObject {
    #[serde(default)]
    stable_id: String,
    name: String,
    #[serde(default)]
    common_name: String,
    kind: String,
    x: f64,
    y: f64,
    semi_major_px: f64,
    semi_minor_px: f64,
    #[serde(default)]
    angle_deg: Option<f64>,
    #[serde(default)]
    outlines: Vec<ServedOutline>,
}

#[cfg(feature = "calibration")]
#[derive(Deserialize)]
struct ServedOutline {
    #[serde(default)]
    quality: String,
    #[serde(default)]
    contours: Vec<ServedContour>,
}

#[cfg(feature = "calibration")]
#[derive(Deserialize)]
struct ServedContour {
    closed: bool,
    points: Vec<[f64; 2]>,
}

#[cfg(feature = "calibration")]
impl ServedObject {
    /// The object on the stack, carried there through `layout` when the
    /// solve is of the stack's reference frame.
    fn placed(self, layout: Option<&SkyLayout>, (width, height): (usize, usize)) -> SkyObject {
        let on_stack = |x: f64, y: f64| -> [f64; 2] {
            match layout {
                Some(layout) => {
                    let (x, y) = layout.source_to_output.apply(x, y);
                    [x, y]
                }
                None => [x, y],
            }
        };
        let center = on_stack(self.x, self.y);
        // The half-axes as the layout carries them.
        let axis = |length: f64, degrees: f64| -> (f64, f64) {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let end = on_stack(self.x + length * cos, self.y + length * sin);
            let (dx, dy) = (end[0] - center[0], end[1] - center[1]);
            (dx.hypot(dy), dy.atan2(dx).to_degrees())
        };
        let angle = self.angle_deg.unwrap_or(0.0);
        let (major, turned) = axis(self.semi_major_px, angle);
        let (minor, _) = axis(self.semi_minor_px, angle + 90.0);
        let (radii, rotation) = ellipse(major, minor, self.angle_deg.map(|_| turned));
        SkyObject {
            id: if self.stable_id.is_empty() {
                self.name.clone()
            } else {
                self.stable_id
            },
            name: self.name,
            common_name: self.common_name,
            kind: self.kind,
            center: center.map(|value| value as f32),
            radii,
            rotation,
            outlines: one_outline(
                self.outlines
                    .into_iter()
                    .filter(|outline| matches!(outline.quality.as_str(), "catalog" | "curated"))
                    .map(|outline| {
                        outline
                            .contours
                            .into_iter()
                            .filter(|contour| contour.closed && contour.points.len() >= 3)
                            .map(|contour| {
                                contour
                                    .points
                                    .into_iter()
                                    .map(|[x, y]| on_stack(x, y).map(|value| value as f32))
                                    .collect()
                            })
                            .collect()
                    }),
                width,
                height,
            ),
            discs: Vec::new(),
        }
    }
}

/// The one outline of an object to use, of those the catalog lists for it.
///
/// They are often one inside another: the edges of the object's brighter
/// and fainter parts. The largest is used, unless it covers most of the
/// picture, when a mask of it would select everything.
fn one_outline(
    outlines: impl Iterator<Item = Vec<Vec<[f32; 2]>>>,
    width: usize,
    height: usize,
) -> Vec<Vec<[f32; 2]>> {
    outlines
        .map(|contours| {
            let covered = (0..GRID * GRID)
                .filter(|at| {
                    let place = |step: usize, extent: usize| {
                        (step as f32 + 0.5) / GRID as f32 * extent as f32
                    };
                    let at = [place(at % GRID, width), place(at / GRID, height)];
                    contours.iter().any(|contour| inside(contour, at))
                })
                .count();
            (covered, contours)
        })
        .filter(|(covered, contours)| {
            !contours.is_empty() && *covered as f64 <= MOST_COVERED * (GRID * GRID) as f64
        })
        .max_by_key(|(covered, _)| *covered)
        .map(|(_, contours)| contours)
        .unwrap_or_default()
}

/// Whether `at` is inside `outline`.
fn inside(outline: &[[f32; 2]], at: [f32; 2]) -> bool {
    let mut within = false;
    let mut last = outline[outline.len() - 1];
    for point in outline {
        let crosses = (point[1] > at[1]) != (last[1] > at[1]);
        if crosses
            && at[0] < (last[0] - point[0]) * (at[1] - point[1]) / (last[1] - point[1]) + point[0]
        {
            within = !within;
        }
        last = *point;
    }
    within
}

/// How far `at` is from the line between `from` and `to`.
fn distance_to_line(at: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let length = dx * dx + dy * dy;
    let along = if length > 0.0 {
        (((at[0] - from[0]) * dx + (at[1] - from[1]) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (from[0] + dx * along - at[0]).hypot(from[1] + dy * along - at[1])
}

/// Discs, each a center and a radius, that together cover what is inside
/// any of the closed `outlines` and nothing outside them: what a mask
/// draws an outline as, since a mask is made of soft circles and ellipses.
/// Corners finer than a hundredth of the outline's size are rounded off.
pub fn covering_discs(outlines: &[Vec<[f32; 2]>]) -> Vec<[f32; 3]> {
    let outlines: Vec<&Vec<[f32; 2]>> = outlines
        .iter()
        .filter(|outline| {
            outline.len() >= 3 && outline.iter().flatten().all(|value| value.is_finite())
        })
        .collect();
    let points = || outlines.iter().flat_map(|outline| outline.iter());
    let least = |axis: usize| points().map(|at| at[axis]).fold(f32::INFINITY, f32::min);
    let most = |axis: usize| {
        points()
            .map(|at| at[axis])
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let (x0, y0, x1, y1) = (least(0), least(1), most(0), most(1));
    let cell = (x1 - x0).max(y1 - y0) / DISC_CELLS as f32;
    if !cell.is_finite() || cell <= 0.0 {
        return Vec::new();
    }
    let columns = ((x1 - x0) / cell).ceil().max(1.0) as usize;
    let rows = ((y1 - y0) / cell).ceil().max(1.0) as usize;
    // Each cell's center, and how far it is from the nearest outline it
    // is inside of: the radius of the largest disc about it. Outlines may
    // overlap, so a cell takes the largest disc of any.
    let mut cells: Vec<([f32; 2], f32)> = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let at = [
                x0 + (column as f32 + 0.5) * cell,
                y0 + (row as f32 + 0.5) * cell,
            ];
            let radius = outlines
                .iter()
                .filter(|outline| inside(outline, at))
                .map(|outline| {
                    (0..outline.len())
                        .map(|line| {
                            distance_to_line(at, outline[line], outline[(line + 1) % outline.len()])
                        })
                        .fold(f32::INFINITY, f32::min)
                })
                .fold(0.0_f32, f32::max);
            if radius >= cell {
                cells.push((at, radius));
            }
        }
    }
    fewest_discs(cells)
}

/// Of `cells`, each a center and the radius of the largest disc about it,
/// the largest disc about any cell that is not covered yet, until all are
/// or there are [`MOST_DISCS`].
fn fewest_discs(mut cells: Vec<([f32; 2], f32)>) -> Vec<[f32; 3]> {
    cells.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut discs: Vec<[f32; 3]> = Vec::new();
    for (at, radius) in cells {
        if discs.len() == MOST_DISCS {
            break;
        }
        let covered = discs
            .iter()
            .any(|disc| (disc[0] - at[0]).hypot(disc[1] - at[1]) <= disc[2] * 0.97);
        if !covered {
            discs.push([at[0], at[1], radius]);
        }
    }
    discs
}

/// Discs, each a center and a radius in the picture's pixels, that
/// together cover the pixels a raster marks: [`covering_discs`] for a
/// part of the picture that has no outline, such as a cloud Seiza found.
///
/// - `region`: the raster's box in the picture, as left, top, width and
///   height in pixels.
/// - `coverage`: the share of each pixel of the box that is marked, row by
///   row. A pixel counts as marked from one half up.
/// - `picture`: the picture's width and height. A box that reaches the
///   picture's edge is covered to the edge: its discs may pass it.
///
/// Empty for a box of no pixels, or a raster of another size than the box.
pub fn discs_of_coverage(
    region: [usize; 4],
    coverage: &[f32],
    picture: (usize, usize),
) -> Vec<[f32; 3]> {
    let [left, top, width, height] = region;
    if width == 0 || height == 0 || coverage.len() != width * height {
        return Vec::new();
    }
    let cell = (width.max(height) as f32 / DISC_CELLS as f32).max(1.0);
    let columns = (width as f32 / cell).ceil().max(1.0) as isize;
    let rows = (height as f32 / cell).ceil().max(1.0) as isize;
    // A cell's center in the picture, where a pixel's center is on a whole
    // number.
    let center = |column: isize, row: isize| {
        [
            left as f32 + (column as f32 + 0.5) * cell - 0.5,
            top as f32 + (row as f32 + 0.5) * cell - 0.5,
        ]
    };
    // Whether a cell is marked. `None` for a cell past the picture's edge,
    // which is neither marked nor an edge of what is.
    let marked = |column: isize, row: isize| -> Option<bool> {
        let [x, y] = center(column, row);
        if x < -0.5 || y < -0.5 || x >= picture.0 as f32 - 0.5 || y >= picture.1 as f32 - 0.5 {
            return None;
        }
        if column < 0 || row < 0 || column >= columns || row >= rows {
            return Some(false);
        }
        let x = ((x - left as f32).round().max(0.0) as usize).min(width - 1);
        let y = ((y - top as f32).round().max(0.0) as usize).min(height - 1);
        Some(coverage[y * width + x] >= 0.5)
    };
    // The cells that are not marked and touch one that is, a ring around
    // the box included: the nearest of them is where a disc must end.
    let mut outside: Vec<[f32; 2]> = Vec::new();
    for row in -1..=rows {
        for column in -1..=columns {
            if marked(column, row) != Some(false) {
                continue;
            }
            let touches = (-1..=1)
                .any(|down| (-1..=1).any(|along| marked(column + along, row + down) == Some(true)));
            if touches {
                outside.push(center(column, row));
            }
        }
    }
    // With nothing outside it, the raster marks all of the picture.
    let all = (picture.0 as f32).hypot(picture.1 as f32);
    let mut cells: Vec<([f32; 2], f32)> = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            if marked(column, row) != Some(true) {
                continue;
            }
            let at = center(column, row);
            // The edge is half a cell short of the nearest cell outside.
            let radius = outside
                .iter()
                .map(|other| (other[0] - at[0]).hypot(other[1] - at[1]) - cell / 2.0)
                .fold(all, f32::min);
            cells.push((at, radius));
        }
    }
    fewest_discs(cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(center: [f32; 2], radii: [f32; 2], rotation: f32) -> SkyObject {
        SkyObject {
            id: "a".into(),
            name: "A 1".into(),
            common_name: String::new(),
            kind: "galaxy".into(),
            center,
            radii,
            rotation,
            outlines: Vec::new(),
            discs: Vec::new(),
        }
    }

    #[test]
    fn discs_cover_a_raster_and_nothing_outside_it() {
        // A letter L in a box of 130 by 130 at (10, 10) of a picture.
        let within = |x: usize, y: usize| x < 50 || y >= 80;
        let coverage: Vec<f32> = (0..130)
            .flat_map(|y| (0..130).map(move |x| if within(x, y) { 1.0 } else { 0.0 }))
            .collect();
        let discs = discs_of_coverage([10, 10, 130, 130], &coverage, (400, 300));
        assert!(!discs.is_empty() && discs.len() <= MOST_DISCS);
        let (mut covered, mut total) = (0_u32, 0_u32);
        for y in 0..300_usize {
            for x in 0..400_usize {
                let marked =
                    (10..140).contains(&x) && (10..140).contains(&y) && within(x - 10, y - 10);
                let drawn = discs
                    .iter()
                    .any(|disc| (disc[0] - x as f32).hypot(disc[1] - y as f32) < disc[2] - 0.5);
                assert!(marked || !drawn, "({x}, {y}) is drawn outside the raster");
                if marked {
                    total += 1;
                    covered += u32::from(drawn);
                }
            }
        }
        assert!(covered * 100 >= total * 85, "{covered} of {total} covered");
        // A raster of another size than its box marks nothing.
        assert!(discs_of_coverage([10, 10, 130, 130], &coverage[1..], (400, 300)).is_empty());
    }

    #[test]
    fn a_raster_at_the_picture_s_edge_is_covered_to_the_edge() {
        // The left half of a picture of 200 by 100, all of it marked.
        let discs = discs_of_coverage([0, 0, 100, 100], &vec![1.0; 10_000], (200, 100));
        let drawn = |x: f32, y: f32| {
            discs
                .iter()
                .any(|disc| (disc[0] - x).hypot(disc[1] - y) < disc[2])
        };
        // The corners at the picture's edge are covered: a disc may pass
        // the edge. The half that is not marked is not.
        assert!(drawn(0.0, 0.0) && drawn(0.0, 99.0) && drawn(50.0, 50.0));
        assert!(!drawn(110.0, 50.0));
        // A raster that marks all of the picture is one disc over it.
        let all = discs_of_coverage([0, 0, 200, 100], &vec![1.0; 20_000], (200, 100));
        assert!(all.iter().any(|disc| disc[2] > 200.0));
    }

    #[cfg(feature = "calibration")]
    #[test]
    fn a_smaller_picture_s_plate_solution_places_the_same_sky() {
        let mut wcs = seiza::Wcs::from_center_scale_rotation(
            (83.8, -5.4),
            (1999.5, 1499.5),
            1.2,
            25.0,
            false,
        );
        let order = 3;
        let terms = seiza::wcs::Sip::forward_terms(order).len();
        wcs.sip = Some(seiza::wcs::Sip {
            order,
            a: (0..terms).map(|at| 1.0e-7 * (at as f64 + 1.0)).collect(),
            b: (0..terms).map(|at| -2.0e-7 * (at as f64 + 1.0)).collect(),
            ap: Vec::new(),
            bp: Vec::new(),
        });
        let smaller = wcs_of_smaller(&wcs, 4.0);
        assert!((smaller.scale_arcsec_per_px() - 4.8).abs() < 1.0e-9);
        for (x, y) in [(0.0, 0.0), (10.0, 700.0), (999.0, 12.5), (500.0, 375.0)] {
            // A smaller pixel's center is the middle of 4 by 4 pixels.
            let (ra, dec) = wcs.pixel_to_world(x * 4.0 + 1.5, y * 4.0 + 1.5);
            let (small_ra, small_dec) = smaller.pixel_to_world(x, y);
            assert!((ra - small_ra).abs() < 1.0e-9, "{x} {y}: {ra} {small_ra}");
            assert!(
                (dec - small_dec).abs() < 1.0e-9,
                "{x} {y}: {dec} {small_dec}"
            );
        }
    }

    #[test]
    fn discs_cover_an_outline_and_nothing_outside_it() {
        // A letter L, which has an inner corner.
        let outline = vec![
            [10.0, 10.0],
            [60.0, 10.0],
            [60.0, 90.0],
            [140.0, 90.0],
            [140.0, 140.0],
            [10.0, 140.0],
        ];
        let discs = covering_discs(std::slice::from_ref(&outline));
        assert!(discs.len() <= MOST_DISCS);
        let (mut covered, mut total) = (0_u32, 0_u32);
        for y in 0..150 {
            for x in 0..150 {
                let at = [x as f32, y as f32];
                let drawn = discs
                    .iter()
                    .any(|disc| (disc[0] - at[0]).hypot(disc[1] - at[1]) < disc[2]);
                let within = inside(&outline, at);
                assert!(within || !drawn, "{at:?} is drawn outside the outline");
                if within {
                    total += 1;
                    covered += u32::from(drawn);
                }
            }
        }
        let share = f64::from(covered) / f64::from(total);
        assert!(share > 0.95, "{share}");
        assert!(covering_discs(&[]).is_empty());
        assert!(covering_discs(&[vec![[1.0, 1.0]; 4]]).is_empty());
    }

    #[test]
    fn the_largest_outline_that_leaves_some_of_the_picture_is_used() {
        let square =
            |from: f32, to: f32| vec![vec![[from, from], [to, from], [to, to], [from, to]]];
        let (whole, middle, core) = (
            square(-50.0, 250.0),
            square(40.0, 160.0),
            square(90.0, 110.0),
        );
        let listed = || [whole.clone(), core.clone(), middle.clone()].into_iter();
        assert_eq!(one_outline(listed(), 200, 200), middle);
        assert!(one_outline([whole.clone()].into_iter(), 200, 200).is_empty());
        assert!(one_outline(std::iter::empty(), 200, 200).is_empty());
    }

    #[test]
    fn objects_are_listed_when_they_suit_the_picture() {
        let of = |name: &str, kind: &str, center, radii| SkyObject {
            id: name.into(),
            name: name.into(),
            kind: kind.into(),
            ..object(center, radii, 0.0)
        };
        let names: Vec<String> = listed(
            vec![
                of("small", "galaxy", [100.0, 100.0], [20.0, 10.0]),
                of("a star", "star", [100.0, 100.0], [20.0, 10.0]),
                of("a dot", "galaxy", [100.0, 100.0], [3.0, 2.0]),
                of("large", "nebula", [200.0, 100.0], [90.0, 60.0]),
                of("large", "nebula", [200.0, 100.0], [90.0, 60.0]),
                of("the whole field", "dark-nebula", [200.0, 150.0], [900.0; 2]),
                of("elsewhere", "nebula", [900.0, 100.0], [90.0, 60.0]),
                of("off the edge", "nebula", [-30.0, 100.0], [60.0, 40.0]),
            ],
            400,
            300,
        )
        .into_iter()
        .map(|object| object.name)
        .collect();
        assert_eq!(names, ["large", "off the edge", "small"]);
    }

    #[test]
    fn an_ellipse_is_kept_out_of_a_background_where_it_lies() {
        let turned = object([200.0, 150.0], [80.0, 20.0], std::f32::consts::FRAC_PI_2);
        let regions = turned.protected_regions(400, 300);
        let [ProtectedRegion::Polygon { points }] = regions.as_slice() else {
            panic!("one polygon");
        };
        let span = |axis: usize, extent: f64| {
            let values: Vec<f64> = points.iter().map(|at| at[axis] * (extent - 1.0)).collect();
            values.iter().copied().fold(f64::MIN, f64::max)
                - values.iter().copied().fold(f64::MAX, f64::min)
        };
        // Turned by a right angle, the long axis lies up and down.
        assert!((span(0, 400.0) - 40.0).abs() < 1.0);
        assert!((span(1, 300.0) - 160.0).abs() < 1.0);
        // A small one is left out with the stars.
        assert!(object([200.0, 150.0], [8.0, 4.0], 0.0)
            .protected_regions(400, 300)
            .is_empty());
    }

    #[test]
    fn an_object_with_no_angle_is_a_circle_of_its_area() {
        assert_eq!(ellipse(40.0, 10.0, None), ([20.0, 20.0], 0.0));
        assert_eq!(ellipse(40.0, 0.0, Some(30.0)), ([40.0, 40.0], 0.0));
        let (radii, rotation) = ellipse(40.0, 10.0, Some(90.0));
        assert_eq!(radii, [40.0, 10.0]);
        assert!((rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[cfg(feature = "calibration")]
    #[test]
    fn a_servers_objects_are_used_without_a_catalog() {
        let folder = tempfile::tempdir().unwrap();
        // The stack is the reference frame turned half around.
        let record = serde_json::json!([{
            "job_id": "job", "group_index": 0, "artifact_revision": "1",
            "sky_orientation": {
                "source": "reference", "output_width": 400, "output_height": 300,
                "source_to_output": {
                    "matrix": [[-1.0, 0.0], [0.0, -1.0]],
                    "translation_x": 399.0, "translation_y": 299.0,
                },
            },
        }]);
        std::fs::write(
            folder.path().join(crate::prepare::SOURCES_FILE),
            record.to_string(),
        )
        .unwrap();
        let identity = crate::calibration::stack_identity("job", 0, "1");
        crate::calibration::write_solve(
            folder.path(),
            &identity,
            &serde_json::json!({
                "wcs": crate::calibration::WcsResponse::tan(&seiza::Wcs {
                    crval: (10.0, 20.0),
                    crpix: (200.0, 150.0),
                    cd: [[-0.0003, 0.0], [0.0, 0.0003]],
                    sip: None,
                }),
                "objects": [
                    { "name": "A 1", "kind": "galaxy", "x": 100.0, "y": 50.0,
                      "semi_major_px": 60.0, "semi_minor_px": 20.0, "angle_deg": 30.0 },
                    { "name": "A 2", "kind": "star", "x": 10.0, "y": 50.0,
                      "semi_major_px": 60.0, "semi_minor_px": 20.0 },
                ],
            }),
        )
        .unwrap();
        // A folder without the catalog.
        let nowhere = GaiaSource::At(folder.path().to_path_buf());
        let found = objects_on(folder.path(), 400, 300, &nowhere).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "A 1");
        assert_eq!(found[0].center, [299.0, 249.0]);
        assert!((found[0].radii[0] - 60.0).abs() < 0.01);
        // Half around, the long axis lies along the same line.
        let turned = f64::from(found[0].rotation).to_degrees().rem_euclid(180.0);
        assert!((turned - 30.0).abs() < 0.01, "{turned}");
    }
}
