//! Finds a picture's depth planes: the nebulae and dust clouds that lie
//! nearer or farther than the picture's main nebula.
//!
//! Seiza's parallax crate finds them. It places a catalogued nebula by the
//! distance the catalog measured for it or borrowed from an object about
//! it, and a dust cloud by the distances of the stars Gaia measured in
//! front of it and behind it. It reads the finished picture, since it
//! tells a nebula's light and a cloud's shadow from the picture's own
//! pixels.
//!
//! [`find_depth_planes`] renders the picture as an export would, makes it
//! smaller, and hands it to Seiza with the picture's plate solution. What
//! Seiza finds comes back as [`DepthPlanes`] in the picture's pixels, for
//! the document to keep. It changes nothing: the caller keeps the planes.
//!
//! Seiza is given the whole picture both as the nebula and as the stars.
//! It finds the stars in it itself, to match them to Gaia.

use std::path::Path;

use psf_studio_core::calibration::{GaiaSource, StarDistanceFile};
use psf_studio_core::sky_objects::{discs_of_coverage, picture_wcs, wcs_of_smaller, Wcs};
use seiza_parallax::{Event, Parallax, ParallaxOptions, Region, SceneOptions};
use uuid::Uuid;

use crate::render::{render_document, LateResults, LayerFiles, RenderDocument, RenderRegion};
use crate::studio_model::{DepthPlane, DepthPlanes, Document, Place};

/// The long side of the picture Seiza reads, in pixels. The planes are
/// clouds many pixels across, and a mask's edge is soft, so a picture of
/// this size places them as well as the full one. It still shows the
/// thousands of stars Seiza counts to map the dust: at half this size too
/// few are found.
pub const LONG_SIDE: usize = 4096;

/// Where the planes are looked for.
pub struct FindDepthPlanes<'a> {
    /// The folder of the picture's sources, which keeps its plate solve.
    pub sources: &'a Path,
    /// Where the object catalog, the object distances and the star
    /// distances are: each may be installed in another place.
    pub catalogs: DepthCatalogs<'a>,
    /// Whether Seiza may ask the Gaia archive for star distances when the
    /// star distance file is not installed or does not reach faint enough.
    pub online: bool,
    /// The distance of the main nebula in parsecs, when a person gives it.
    /// `None` leaves it to Seiza: the distance of the catalogued object at
    /// the picture's center, or of the stars about it.
    pub nebula_distance_pc: Option<f64>,
    /// How the picture is rendered: a way to stop and to follow progress.
    /// Its region is not used: the planes are found on the whole frame.
    pub render: RenderDocument,
}

/// Where the catalogs that place a picture's planes are.
#[derive(Clone, Copy)]
pub struct DepthCatalogs<'a> {
    /// The object catalog: the nebulae on the picture and their outlines.
    pub objects: &'a GaiaSource,
    /// The distances of the catalog's objects.
    pub object_distances: &'a GaiaSource,
    /// The distances Gaia measured for the stars.
    pub star_distances: &'a GaiaSource,
}

/// What was found.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundDepthPlanes {
    pub planes: DepthPlanes,
    /// The stars Seiza found, and how many of them Gaia gave a distance.
    pub stars: usize,
    pub stars_with_distance: usize,
    /// What Seiza went without, in its words: a catalog that is missing,
    /// a plane left out.
    pub warnings: Vec<String>,
    /// What Seiza did and chose, in its words, in order.
    pub notes: Vec<String>,
}

/// The depth planes of the picture `document` describes, from its prepared
/// store.
///
/// `store`, `files` and `late` are as [`render_document`] takes them. The
/// picture is rendered at [`Place::Final`], whole and upright, so a plane
/// is in the document's pixels whatever the crop.
///
/// Refused, with the reason in words for a person, for a picture without
/// a plate solve, and when neither the catalog nor Gaia gives the main
/// nebula a distance.
pub fn find_depth_planes(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    find: &FindDepthPlanes,
) -> Result<FoundDepthPlanes, String> {
    let options = RenderDocument {
        region: RenderRegion::Frame,
        ..find.render.clone()
    };
    let rendered = render_document(document, store, files, late, &Place::Final, &options)?;
    let image = &rendered.image;
    if image.channels != 3 {
        return Err("the picture was not rendered in color".to_string());
    }
    let wcs = picture_wcs(find.sources, image.width, image.height)
        .map_err(|why| format!("the picture's place on the sky is not known: {why}"))?;
    let stopped = || {
        options
            .stop
            .as_ref()
            .is_some_and(|stop| stop.is_cancelled())
    };
    planes_of_picture(
        &image.data,
        (image.width, image.height),
        &wcs,
        find.catalogs,
        find.online,
        find.nebula_distance_pc,
        &stopped,
    )
}

/// The depth planes of a finished picture: `rgb` is red, green and blue
/// interleaved, on the picture's curve, `size` its width and height, and
/// `wcs` its plate solution. Values above 1 count as 1. The rest is as
/// [`FindDepthPlanes`] gives it.
pub fn planes_of_picture(
    rgb: &[f32],
    size: (usize, usize),
    wcs: &Wcs,
    catalogs: DepthCatalogs,
    online: bool,
    nebula_distance_pc: Option<f64>,
    stopped: &dyn Fn() -> bool,
) -> Result<FoundDepthPlanes, String> {
    let (small, factor) = smaller(rgb, size, LONG_SIDE)?;
    let small_size = (small.width() as usize, small.height() as usize);
    let wcs = wcs_of_smaller(wcs, factor as f64);
    // `None` is Seiza's standard places.
    let given = |source: &GaiaSource| source.given().map(Path::to_path_buf);
    let options = ParallaxOptions {
        scene: SceneOptions {
            auto_planes: true,
            online,
            distance_pc: nebula_distance_pc.filter(|parsecs| parsecs.is_finite() && *parsecs > 0.0),
            objects: given(catalogs.objects),
            object_distances: given(catalogs.object_distances),
            star_distances: given(catalogs.star_distances),
            // As faint as the installed star distances reach.
            gaia_max_mag: StarDistanceFile::match_magnitude(
                catalogs.star_distances,
                SceneOptions::default().gaia_max_mag,
            ),
            ..SceneOptions::default()
        },
        ..ParallaxOptions::default()
    };
    let (mut warnings, mut notes) = (Vec::new(), Vec::new());
    let mut report = |event: Event| match event {
        Event::Warning(words) => warnings.push(words.to_string()),
        Event::Note(words) => notes.push(words.to_string()),
        _ => {}
    };
    let parallax = Parallax::prepare(&small, &small, &wcs, &options, &mut report, stopped)
        .map_err(|error| match error {
            seiza_parallax::pipeline::Error::NoDistance => {
                "neither the object catalog nor Gaia's star \
                 distances place this picture's main nebula, so nothing can be said to lie in \
                 front of it or behind it. Install Object catalog, Object distances and Star \
                 distances in Settings, under Catalogs and models."
                    .to_string()
            }
            other => other.to_string(),
        })?;
    let summary = parallax.summary();
    let scene = parallax.scene();
    let planes = scene
        .planes
        .iter()
        .filter_map(|plane| {
            // The summary lists the planes that were lifted, by name.
            let listed = summary
                .planes
                .iter()
                .find(|listed| listed.name == plane.name)?;
            let Placed {
                center,
                radii,
                discs,
            } = placed(&plane.region, factor, small_size, size)?;
            Some(DepthPlane {
                id: Uuid::new_v4(),
                name: plane.name.clone(),
                distance_pc: plane.distance_pc,
                basis: listed.basis.clone(),
                dark: listed.absorbs,
                object: listed.object.clone(),
                share: listed.coverage as f32,
                center,
                radii,
                discs,
            })
        })
        .collect();
    Ok(FoundDepthPlanes {
        planes: DepthPlanes {
            nebula_distance_pc: summary.background_distance_pc,
            nebula_basis: summary.background_basis.clone(),
            planes,
        }
        .nearest_first(),
        stars: summary.detected_stars,
        stars_with_distance: summary.with_distance,
        warnings,
        notes,
    })
}

/// A plane's part of the picture as the document keeps it, in the
/// picture's own pixels.
struct Placed {
    /// The center of the box around the plane, and half the box's size.
    center: [f32; 2],
    radii: [f32; 2],
    /// The discs that cover the plane.
    discs: Vec<[f32; 3]>,
}

/// A plane's region of the smaller picture, placed in the picture it was
/// made `factor` times smaller from. `None` for a region that covers
/// nothing.
fn placed(
    region: &Region,
    factor: usize,
    small: (usize, usize),
    picture: (usize, usize),
) -> Option<Placed> {
    let discs = discs_of_coverage(
        [region.left, region.top, region.width, region.height],
        &region.coverage,
        small,
    );
    if discs.is_empty() {
        return None;
    }
    let scale = factor as f32;
    // A smaller pixel's center lies between the pixels it is made of.
    let along = |value: f32| value * scale + (scale - 1.0) / 2.0;
    let discs = discs
        .into_iter()
        .map(|[x, y, radius]| [along(x), along(y), radius * scale])
        .collect();
    let radii = [region.width as f32 / 2.0, region.height as f32 / 2.0];
    let center = [
        along(region.left as f32 + radii[0] - 0.5).min(picture.0 as f32),
        along(region.top as f32 + radii[1] - 0.5).min(picture.1 as f32),
    ];
    Some(Placed {
        center,
        radii: radii.map(|radius| radius * scale),
        discs,
    })
}

/// `rgb` made smaller by a whole number, so that its long side is at most
/// `side` pixels: each pixel the mean of a square of the picture's, with
/// values kept from 0 to 1. Returns the image and the number.
fn smaller(
    rgb: &[f32],
    size: (usize, usize),
    side: usize,
) -> Result<(image::Rgb32FImage, usize), String> {
    smaller_part(rgb, size, [0, 0, size.0, size.1], side, 1.0)
}

/// [`smaller`] of the part of the picture `part` gives as x, y, width and
/// height, with values kept up to `most`: 1 for SDR white, or an HDR
/// picture's peak.
pub(crate) fn smaller_part(
    rgb: &[f32],
    (width, height): (usize, usize),
    [left, top, part_width, part_height]: [usize; 4],
    side: usize,
    most: f32,
) -> Result<(image::Rgb32FImage, usize), String> {
    let inside = left
        .checked_add(part_width)
        .is_some_and(|right| right <= width)
        && top
            .checked_add(part_height)
            .is_some_and(|bottom| bottom <= height);
    if part_width == 0 || part_height == 0 || !inside || rgb.len() != width * height * 3 {
        return Err("the picture has no pixels".to_string());
    }
    let factor = part_width.max(part_height).div_ceil(side.max(1)).max(1);
    let (small_width, small_height) = ((part_width / factor).max(1), (part_height / factor).max(1));
    let factor = factor.min(part_width).min(part_height);
    let mut data = vec![0.0_f32; small_width * small_height * 3];
    let share = 1.0 / (factor * factor) as f32;
    for (row, out) in data.chunks_exact_mut(small_width * 3).enumerate() {
        for y in top + row * factor..top + (row + 1) * factor {
            let line = &rgb[y * width * 3..(y + 1) * width * 3];
            for (column, pixel) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                for x in left + column * factor..left + (column + 1) * factor {
                    for channel in 0..3 {
                        let value = line[x * 3 + channel];
                        if value.is_finite() {
                            pixel[channel] += value.clamp(0.0, most) * share;
                        }
                    }
                }
            }
        }
    }
    image::Rgb32FImage::from_raw(small_width as u32, small_height as u32, data)
        .map(|image| (image, factor))
        .ok_or_else(|| "the picture is too large to make smaller".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_made_smaller_by_a_whole_number() {
        // 8 by 4, each pixel its column's number in red.
        let rgb: Vec<f32> = (0..4)
            .flat_map(|_| (0..8).flat_map(|x| [x as f32 / 10.0, 2.0, f32::NAN]))
            .collect();
        let (small, factor) = smaller(&rgb, (8, 4), 4).unwrap();
        assert_eq!((small.width(), small.height(), factor), (4, 2, 2));
        let first = small.get_pixel(0, 0).0;
        // The mean of columns 0 and 1; a value above 1 counts as 1, and
        // one that is not a number as 0.
        assert!((first[0] - 0.05).abs() < 1.0e-6);
        assert_eq!((first[1], first[2]), (1.0, 0.0));
        let (same, factor) = smaller(&rgb, (8, 4), 8).unwrap();
        assert_eq!((same.width(), same.height(), factor), (8, 4, 1));
    }

    #[test]
    fn a_region_of_the_smaller_picture_is_placed_in_the_picture_s_pixels() {
        // A square of 20 by 20 at (10, 30) of a picture made 4 times
        // smaller: pixels 40 to 119 across and 120 to 199 down.
        let region = Region {
            left: 10,
            top: 30,
            width: 20,
            height: 20,
            coverage: vec![1.0; 400],
        };
        let Placed {
            center,
            radii,
            discs,
        } = placed(&region, 4, (100, 100), (400, 400)).unwrap();
        assert_eq!(radii, [40.0, 40.0]);
        assert!((center[0] - 79.5).abs() < 1.0e-3 && (center[1] - 159.5).abs() < 1.0e-3);
        // The largest disc is the square's inscribed circle.
        let largest = discs[0];
        assert!((largest[0] - 79.5).abs() <= 4.0 && (largest[1] - 159.5).abs() <= 4.0);
        assert!((largest[2] - 40.0).abs() <= 4.0, "{largest:?}");
        // Nothing is drawn outside the square.
        for [x, y, radius] in &discs {
            assert!(x - radius >= 37.0 && x + radius <= 122.0, "{x} {radius}");
            assert!(y - radius >= 117.0 && y + radius <= 202.0, "{y} {radius}");
        }
        let empty = Region {
            coverage: vec![0.0; 400],
            ..region
        };
        assert!(placed(&empty, 4, (100, 100), (400, 400)).is_none());
    }
}
