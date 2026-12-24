//! The canvas several channels' stacks are placed on, from their FITS
//! headers.
//!
//! Stacks fused from several telescopes are placed on a canvas laid out on
//! the sky, which every filter of the picture shares. Two stacks on one
//! canvas have the same sky at every pixel, so they need no registration.

use seiza_fits::HeaderValue;
use std::path::Path;

/// The FITS keyword with the id of the canvas a stack is on. Canvases that
/// differ in any pixel's place have different ids.
pub const CANVAS_CARD: &str = "FUSCANV";

/// The id of the canvas a stack is on. `None` for a stack that was not
/// placed on one.
pub fn canvas_of(headers: &[(String, HeaderValue)]) -> Option<&str> {
    headers
        .iter()
        .rev()
        .find(|(key, _)| key.trim() == CANVAS_CARD)
        .and_then(|(_, value)| match value {
            HeaderValue::String(id) => Some(id.trim()),
            _ => None,
        })
        .filter(|id| !id.is_empty())
}

/// Whether two stacks, by their headers and their sizes, are on one canvas,
/// so that each pixel of one is the same sky as that pixel of the other.
pub fn on_one_canvas(
    left: (&[(String, HeaderValue)], (usize, usize)),
    right: (&[(String, HeaderValue)], (usize, usize)),
) -> bool {
    left.1 == right.1 && canvas_of(left.0).is_some_and(|canvas| canvas_of(right.0) == Some(canvas))
}

/// The plate solution of the canvas the stack at `path` is on. `None` for a
/// stack that was not placed on one: the solution in its header may be a
/// frame's, for that frame's pixels.
pub fn canvas_solution(path: &Path) -> Option<seiza::Wcs> {
    canvas_of(&seiza_image_io::read_header(path).ok()?.cards)?;
    seiza_image_io::read_solve_prior(path).ok()?.wcs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(canvas: &str) -> Vec<(String, HeaderValue)> {
        vec![
            ("NAXIS".into(), HeaderValue::Integer(2)),
            (CANVAS_CARD.into(), HeaderValue::String(canvas.into())),
        ]
    }

    #[test]
    fn stacks_share_a_canvas_only_by_its_id_and_size() {
        let (one, two) = (headers("a1"), headers("a1 "));
        assert!(on_one_canvas((&one, (8, 6)), (&two, (8, 6))));
        assert!(!on_one_canvas((&one, (8, 6)), (&two, (8, 7))));
        assert!(!on_one_canvas((&one, (8, 6)), (&headers("b2"), (8, 6))));
        // Two stacks that name no canvas are not on one.
        assert!(!on_one_canvas((&[], (8, 6)), (&[], (8, 6))));
        assert!(!on_one_canvas(
            (&headers(""), (8, 6)),
            (&headers(""), (8, 6))
        ));
    }
}
