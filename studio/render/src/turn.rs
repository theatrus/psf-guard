//! A picture turned on the surface, and the crop frame drawn over it.
//!
//! Seiza's compositor draws a picture upright. A crop with an angle shows
//! the picture turned, so the renderer has the compositor draw each pane
//! upright into a square cell large enough to hold the pane at any angle,
//! and the present pass reads each surface pixel from the cell through the
//! turn. The functions here work out where things are for that: which part
//! of the document a turned pane shows, how large a cell is, and where the
//! crop frame is on the surface. On the surface the frame is upright at
//! any angle, because the picture is turned under it.

use crate::renderer::View;

/// The most guide lines the present pass draws inside the crop frame.
pub const MAX_GUIDES: usize = 64;

/// The sine and cosine of an angle in degrees, exact at quarter turns, so
/// a picture turned by a quarter turn is read from whole pixels.
pub(crate) fn sin_cos(degrees: f32) -> (f64, f64) {
    let quarters = f64::from(degrees) / 90.0;
    if quarters == quarters.round() {
        match (quarters as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    } else {
        f64::from(degrees).to_radians().sin_cos()
    }
}

/// Half the width and half the height of the upright part of the document
/// that holds everything a pane of `size` surface pixels shows at `zoom`
/// when the picture is turned by `turn` degrees.
pub(crate) fn visible_half(size: (f64, f64), zoom: f64, turn: f32) -> [f64; 2] {
    let (sin, cos) = sin_cos(turn);
    let (sin, cos) = (sin.abs(), cos.abs());
    [
        (size.0 * cos + size.1 * sin) / (2.0 * zoom),
        (size.0 * sin + size.1 * cos) / (2.0 * zoom),
    ]
}

/// The side of the square cell each of `panes` panes of `size` surface
/// pixels is drawn into upright, and how many cell pixels one surface
/// pixel is. A cell is as wide as the pane's diagonal, which holds the
/// pane at any angle, so one surface pixel is one cell pixel. Where the
/// cells side by side would be wider than `largest`, the widest texture
/// the GPU has, they are smaller and the picture is drawn softer.
pub(crate) fn cell_side(size: (u32, u32), panes: usize, largest: u32) -> (u32, f64) {
    let diagonal = f64::from(size.0).hypot(f64::from(size.1)).ceil().max(1.0);
    let room = f64::from(largest / panes.max(1) as u32).max(1.0);
    let side = diagonal.min(room);
    (side as u32, side / diagonal)
}

/// Where the crop frame is on the surface for a pane laid out in
/// `viewport`: left, top, right and bottom in surface pixels, not cut off
/// at the pane's edges. The frame is `crop` (left, top, right and bottom
/// in document pixels before the picture is turned), or the whole
/// `document`, and the picture is turned by `turn` degrees clockwise about
/// the frame's centre, which is how the view shows it.
pub(crate) fn frame_on_surface(
    document: [u32; 2],
    crop: Option<[f32; 4]>,
    view: View,
    turn: f32,
    viewport: [u32; 4],
) -> [f64; 4] {
    let [left, top, right, bottom] = crop.map(|crop| crop.map(f64::from)).unwrap_or([
        0.0,
        0.0,
        f64::from(document[0]),
        f64::from(document[1]),
    ]);
    let middle = [
        f64::from(viewport[0]) + f64::from(viewport[2]) / 2.0,
        f64::from(viewport[1]) + f64::from(viewport[3]) / 2.0,
    ];
    // The frame's centre, from the view's centre, as the surface shows it.
    let (sin, cos) = sin_cos(turn);
    let from_view = [
        (left + right) / 2.0 - view.center[0],
        (top + bottom) / 2.0 - view.center[1],
    ];
    let center = [
        middle[0] + (from_view[0] * cos - from_view[1] * sin) * view.zoom,
        middle[1] + (from_view[0] * sin + from_view[1] * cos) * view.zoom,
    ];
    let half = [
        (right - left) / 2.0 * view.zoom,
        (bottom - top) / 2.0 * view.zoom,
    ];
    [
        center[0] - half[0],
        center[1] - half[1],
        center[0] + half[0],
        center[1] + half[1],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_pane_shows_more_of_the_document_than_an_upright_one() {
        assert_eq!(visible_half((800.0, 600.0), 2.0, 0.0), [200.0, 150.0]);
        // A quarter turn changes width and height.
        assert_eq!(visible_half((800.0, 600.0), 2.0, 90.0), [150.0, 200.0]);
        assert_eq!(visible_half((800.0, 600.0), 2.0, -90.0), [150.0, 200.0]);
        let [across, down] = visible_half((800.0, 600.0), 1.0, 45.0);
        let expected = 1400.0 / 2.0 / 2f64.sqrt();
        assert!((across - expected).abs() < 1e-9 && (down - expected).abs() < 1e-9);
    }

    #[test]
    fn a_cell_holds_its_pane_at_any_angle_unless_the_gpu_has_no_texture_that_wide() {
        assert_eq!(cell_side((800, 600), 1, 8192), (1000, 1.0));
        assert_eq!(cell_side((800, 600), 2, 8192), (1000, 1.0));
        // Three cells of 1000 do not fit in 2400, so each is 800 wide and
        // the picture is drawn at four fifths of its size.
        assert_eq!(cell_side((800, 600), 3, 2400), (800, 0.8));
    }

    #[test]
    fn a_crop_frame_is_upright_on_the_surface_at_any_angle() {
        let view = View {
            center: [500.0, 250.0],
            zoom: 0.5,
        };
        let viewport = [10, 0, 800, 600];
        // Upright, with no crop: the whole document.
        assert_eq!(
            frame_on_surface([1000, 500], None, view, 0.0, viewport),
            [160.0, 175.0, 660.0, 425.0]
        );
        // A frame about the view's centre stays where it is as the picture
        // turns under it.
        let crop = Some([300.0, 150.0, 700.0, 350.0]);
        for turn in [0.0, 17.0, 90.0, -45.0] {
            assert_eq!(
                frame_on_surface([1000, 500], crop, view, turn, viewport),
                [310.0, 250.0, 510.0, 350.0]
            );
        }
        // A frame away from the view's centre goes round it with the
        // picture: 200 document pixels right of the centre is 100 surface
        // pixels below it after a quarter turn clockwise.
        let aside = Some([650.0, 200.0, 750.0, 300.0]);
        assert_eq!(
            frame_on_surface([1000, 500], aside, view, 90.0, viewport),
            [385.0, 375.0, 435.0, 425.0]
        );
    }
}
