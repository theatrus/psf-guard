//! A layer's image file as planes of the picture's frame.
//!
//! A layer can show an image file. This file reads one into a plane per
//! channel, placed in the picture's frame. Copying the file into the
//! picture's folder and following it for changes are PSF Studio's.

use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
use std::path::Path;
use uuid::Uuid;

/// The extensions of the files a layer can show.
pub const LAYER_FILE_EXTENSIONS: [&str; 7] = ["tif", "tiff", "png", "fits", "fit", "fts", "xisf"];

/// Whether a layer can show the file at `path`, by its extension.
pub fn is_layer_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            LAYER_FILE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// The picture a file is read for.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The picture's whole frame, as width and height.
    pub size: (u32, u32),
    /// The picture's crop, as x, y, width and height, when it has one
    /// and it is upright.
    pub crop: Option<[u32; 4]>,
    /// The width and height of the picture's crop when it is rotated. A
    /// file of that size, as an export of the picture is, is the picture
    /// turned, and a layer shows a file upright in the picture's frame, so
    /// it is refused: placed at any corner it would show the wrong sky.
    pub rotated_crop: Option<(u32, u32)>,
    /// Where the layer's file was placed before, for a file smaller than
    /// the frame.
    pub origin: Option<[u32; 2]>,
    /// How many pyramid levels the store has.
    pub levels: usize,
}

impl Frame {
    /// Where a file of `width` by `height` pixels goes in the picture:
    /// `Some(None)` for a file of the whole frame, `Some(Some(corner))`
    /// for a smaller file placed where it was before or, failing that, at
    /// the crop's corner when it is the crop's size. `None` when the file
    /// fits neither.
    fn place(&self, width: usize, height: usize) -> Option<Option<[u32; 2]>> {
        let (frame_width, frame_height) = (self.size.0 as usize, self.size.1 as usize);
        if (width, height) == (frame_width, frame_height) {
            return Some(None);
        }
        let fits = |[x, y]: [u32; 2]| {
            x as usize + width <= frame_width && y as usize + height <= frame_height
        };
        if let Some(origin) = self.origin.filter(|origin| fits(*origin)) {
            return Some(Some(origin));
        }
        self.crop
            .filter(|[_, _, crop_width, crop_height]| {
                (*crop_width as usize, *crop_height as usize) == (width, height)
            })
            .map(|[x, y, _, _]| [x, y])
            .filter(|origin| fits(*origin))
            .map(Some)
    }
}

/// The file at `path` as planes for the layer `layer`, one per channel:
/// red, green and blue, or one gray channel, each the size of the
/// picture's frame, and where the file is placed in it.
///
/// A file of the frame's size fills it. A smaller file is placed where
/// `frame` says: where it was before, or at the crop's corner when it is
/// the crop's size, as an export is; the rest of the frame is black. Any
/// other size is refused, with the file's size, the picture's and the
/// crop's.
pub fn read_planes(
    path: &Path,
    name: &str,
    layer: Uuid,
    frame: Frame,
) -> Result<(Vec<DerivedPlane>, Option<[u32; 2]>), String> {
    let image = seiza_image_io::open(path).map_err(|error| format!("{name}: {error}"))?;
    let (frame_width, frame_height) = (frame.size.0 as usize, frame.size.1 as usize);
    let Some(origin) = frame.place(image.width, image.height) else {
        if let Some((width, height)) = frame.rotated_crop {
            let export = if (image.width, image.height) == (width as usize, height as usize) {
                " The file is the size of the rotated crop, as an export of this picture is, and a rotated file cannot be placed."
            } else {
                ""
            };
            return Err(format!(
                "{name} is {} × {} pixels and the picture is {} × {}, with a rotated crop of {width} × {height}.{export} While the crop is rotated, a layer shows only a file of the picture's whole size, which lines up with it before the crop.",
                image.width, image.height, frame.size.0, frame.size.1
            ));
        }
        let crop = match frame.crop {
            Some([_, _, width, height]) if (width, height) != frame.size => {
                format!(", cropped to {width} × {height}")
            }
            _ => String::new(),
        };
        return Err(format!(
            "{name} is {} × {} pixels and the picture is {} × {}{crop}. A layer shows a file of the picture's size or of its crop's.",
            image.width, image.height, frame.size.0, frame.size.1
        ));
    };
    let [left, top] = origin.map_or([0, 0], |[x, y]| [x as usize, y as usize]);
    let channels = image.channels.max(1);
    let planes = (0..channels.min(3))
        .map(|channel| {
            let mut samples = vec![0.0_f32; frame_width * frame_height];
            for row in 0..image.height {
                let from = row * image.width;
                let to = (top + row) * frame_width + left;
                for (column, sample) in samples[to..to + image.width].iter_mut().enumerate() {
                    *sample = image
                        .samples
                        .get((from + column) * channels + channel)
                        .copied()
                        .unwrap_or(0.0);
                }
            }
            DerivedPlane::of_samples(
                DerivedKey {
                    kind: DerivedKind::File {
                        layer,
                        channel: channel as u8,
                    },
                    bands: Vec::new(),
                    states: Vec::new(),
                    range: (0.0, 1.0),
                },
                frame_width,
                frame_height,
                samples,
                frame.levels,
            )
        })
        .collect();
    Ok((planes, origin))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_shows_a_file_of_the_picture_s_size_or_of_its_crop_s() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("small.tif");
        let pixels: Vec<f32> = (0..4 * 2)
            .flat_map(|at| [at as f32 / 8.0, 0.25, 1.5])
            .collect();
        seiza_image_io::save_float_tiff(
            &path,
            4,
            2,
            seiza_fits::F32ImageData::RgbInterleaved(&pixels),
            None,
        )
        .unwrap();
        let layer = Uuid::new_v4();
        let frame = |size, crop, origin| Frame {
            size,
            crop,
            rotated_crop: None,
            origin,
            levels: 1,
        };
        let read = |frame| read_planes(&path, "small.tif", layer, frame);
        let (planes, origin) = read(frame((4, 2), None, None)).ok().unwrap();
        assert_eq!(origin, None);
        assert_eq!(planes.len(), 3);
        assert_eq!(planes[2].key.kind, DerivedKind::File { layer, channel: 2 });
        let whole = seiza_compose::ReferenceRegion {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        };
        assert_eq!(planes[0].read(whole)[3], 3.0 / 8.0);
        assert_eq!(planes[1].read(whole), vec![0.25; 8]);
        // A float file's values above SDR white are kept, for an HDR picture.
        assert_eq!(planes[2].read(whole), vec![1.5; 8]);
        // A file of the crop's size, as an export is, goes at the crop's
        // corner in a plane of the whole frame; the rest is black.
        let cropped = frame((8, 5), Some([3, 2, 4, 2]), None);
        let (planes, origin) = read(cropped).ok().unwrap();
        assert_eq!(origin, Some([3, 2]));
        let frame_region = seiza_compose::ReferenceRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 5,
        };
        let green = planes[1].read(frame_region);
        let placed: Vec<usize> = (0..40).filter(|at| green[*at] == 0.25).collect();
        assert_eq!(placed, [19, 20, 21, 22, 27, 28, 29, 30]);
        assert_eq!(planes[0].read(frame_region)[2 * 8 + 3 + 1], 1.0 / 8.0);
        // Once placed, it stays there when the crop changes.
        let moved = frame((8, 5), Some([0, 0, 6, 4]), Some([3, 2]));
        assert_eq!(read(moved).ok().unwrap().1, Some([3, 2]));
        // A place the file no longer fits is not used.
        let outside = frame((8, 5), None, Some([6, 4]));
        assert!(read(outside).is_err());
        // Any other size is refused, with the sizes.
        let refused = read(frame((6248, 4176), Some([42, 45, 6164, 4086]), None))
            .err()
            .expect("a file of another size is refused");
        assert_eq!(
            refused,
            "small.tif is 4 × 2 pixels and the picture is 6248 × 4176, cropped to 6164 × 4086. A layer shows a file of the picture's size or of its crop's."
        );
        // A rotated crop has no corner to place a file of its size at: the
        // file is refused, and the message says which size does line up.
        let rotated = Frame {
            rotated_crop: Some((4, 2)),
            ..frame((8, 5), None, None)
        };
        assert_eq!(
            read(rotated).err().unwrap(),
            "small.tif is 4 × 2 pixels and the picture is 8 × 5, with a rotated crop of 4 × 2. The file is the size of the rotated crop, as an export of this picture is, and a rotated file cannot be placed. While the crop is rotated, a layer shows only a file of the picture's whole size, which lines up with it before the crop."
        );
        // A file placed before the crop was rotated keeps its place.
        let placed = Frame {
            rotated_crop: Some((6, 3)),
            ..frame((8, 5), None, Some([1, 1]))
        };
        assert_eq!(read(placed).ok().unwrap().1, Some([1, 1]));
        let uncropped = read(frame((6248, 4176), None, None)).err().unwrap();
        assert_eq!(
            uncropped,
            "small.tif is 4 × 2 pixels and the picture is 6248 × 4176. A layer shows a file of the picture's size or of its crop's."
        );
        assert!(is_layer_file(Path::new("/x/Iris.XISF")));
        assert!(!is_layer_file(Path::new("/x/Iris.jpg")));
        assert!(!is_layer_file(Path::new("/x/Iris")));
    }
}
