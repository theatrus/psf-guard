use anyhow::Result;

pub mod star_selection;
pub mod text_render;
mod visualize_psf_multi;

pub use self::visualize_psf_multi::{visualize_psf_multi, PsfGrid};

/// Wrapper for backwards compatibility
pub fn visualize_psf_residuals(
    fits_path: &str,
    output: Option<String>,
    star_index: Option<usize>,
    psf_type: &str,
    max_stars: usize,
    verbose: bool,
) -> Result<()> {
    // If a specific star index is requested, show just that one star
    let num_stars = if star_index.is_some() {
        1
    } else {
        max_stars.min(9)
    };

    // Call the multi-star version with appropriate parameters
    visualize_psf_multi(
        fits_path,
        output,
        &PsfGrid {
            num_stars,
            psf_type,
            // The best fits first, three to a row.
            sort_by: "r2",
            grid_cols: 3,
            selection_mode: "top",
        },
        verbose,
    )
}
