//! The regions of a frame a quality issue points at, as overlays for the
//! image, and the glow cells no cataloged emission explains.

use super::{CatalogedExtendedEmission, ImageMetrics, QualityRegionEvidence, QualityRegionOverlay};

#[derive(Clone, Copy)]
pub(super) enum QualityOverlayKind {
    Obstruction,
    LocalExtinction,
    BackgroundRise,
    StaticGlow,
}

pub(super) fn quality_region_overlay(
    evidence: Option<&QualityRegionEvidence>,
    kind: QualityOverlayKind,
) -> Option<QualityRegionOverlay> {
    let evidence = evidence?;
    let cells = evidence.grid_cols.checked_mul(evidence.grid_rows)?;
    if cells == 0 || evidence.image_width == 0 || evidence.image_height == 0 {
        return None;
    }

    let keep = |values: &[bool], enabled: bool| {
        if enabled && values.len() == cells {
            values.to_vec()
        } else {
            vec![false; cells]
        }
    };
    let low_star_cells = keep(
        &evidence.low_star_cells,
        matches!(kind, QualityOverlayKind::Obstruction),
    );
    let extinction_cells = keep(
        &evidence.extinction_cells,
        matches!(kind, QualityOverlayKind::LocalExtinction),
    );
    let star_loss_cells = keep(
        &evidence.star_loss_cells,
        matches!(kind, QualityOverlayKind::LocalExtinction),
    );
    let background_rise_cells = keep(
        &evidence.background_rise_cells,
        matches!(kind, QualityOverlayKind::BackgroundRise),
    );
    let background_fall_cells = keep(
        &evidence.background_fall_cells,
        matches!(kind, QualityOverlayKind::LocalExtinction),
    );
    let glow_cells = keep(
        &evidence.glow_cells,
        matches!(kind, QualityOverlayKind::StaticGlow),
    );

    let any_flagged = [
        &low_star_cells,
        &extinction_cells,
        &star_loss_cells,
        &background_rise_cells,
        &background_fall_cells,
        &glow_cells,
    ]
    .into_iter()
    .any(|mask| mask.iter().any(|&flagged| flagged));
    any_flagged.then_some(QualityRegionOverlay {
        grid_cols: evidence.grid_cols,
        grid_rows: evidence.grid_rows,
        image_width: evidence.image_width,
        image_height: evidence.image_height,
        low_star_cells,
        extinction_cells,
        star_loss_cells,
        background_rise_cells,
        background_fall_cells,
        glow_cells,
    })
}

pub(super) fn quality_region_overlay_with_glow_cells(
    evidence: Option<&QualityRegionEvidence>,
    glow_cells: Option<&[bool]>,
) -> Option<QualityRegionOverlay> {
    let evidence = evidence?;
    let mut filtered = evidence.clone();
    if let Some(glow_cells) = glow_cells {
        filtered.glow_cells = glow_cells.to_vec();
    }
    quality_region_overlay(Some(&filtered), QualityOverlayKind::StaticGlow)
}

/// Remove static-glow cells that a fresh solve places on a large cataloged
/// emission region. The catalog is context only: if the scan lacks its cell
/// mask, or any bright cell lies outside the projected regions, the detector
/// keeps the finding.
pub(super) fn unexplained_static_glow_cells(image: &ImageMetrics) -> Option<Vec<bool>> {
    let evidence = image.spatial_evidence.as_ref()?;
    let cells = evidence.grid_cols.checked_mul(evidence.grid_rows)?;
    if cells == 0
        || evidence.image_width == 0
        || evidence.image_height == 0
        || evidence.glow_cells.len() != cells
        || !evidence.glow_cells.iter().any(|&flagged| flagged)
    {
        return None;
    }

    let regions = image
        .astrometry
        .as_ref()
        .filter(|astrometry| astrometry.pixel_solved)
        .map(|astrometry| astrometry.cataloged_extended_emission.as_slice())
        .unwrap_or_default();
    if regions.is_empty() {
        return Some(evidence.glow_cells.clone());
    }

    let cell_width = evidence.image_width as f64 / evidence.grid_cols as f64;
    let cell_height = evidence.image_height as f64 / evidence.grid_rows as f64;

    Some(
        evidence
            .glow_cells
            .iter()
            .enumerate()
            .map(|(index, &flagged)| {
                if !flagged {
                    return false;
                }
                let col = index % evidence.grid_cols;
                let row = index / evidence.grid_cols;
                let x = (col as f64 + 0.5) * cell_width;
                let y = (row as f64 + 0.5) * cell_height;
                let explained = regions
                    .iter()
                    .any(|region| emission_region_covers_cell(region, x, y));
                !explained
            })
            .collect(),
    )
}

fn emission_region_covers_cell(
    region: &CatalogedExtendedEmission,
    cell_x: f64,
    cell_y: f64,
) -> bool {
    let angle = region.angle_deg.unwrap_or(0.0).to_radians();
    let cos = angle.cos();
    let sin = angle.sin();
    let dx = cell_x - region.x;
    let dy = cell_y - region.y;
    let major_offset = cos * dx + sin * dy;
    let minor_offset = -sin * dx + cos * dy;
    let major = region.semi_major_px.max(0.0);
    let minor = region.semi_minor_px.max(0.0);
    major > 0.0
        && minor > 0.0
        && (major_offset / major).powi(2) + (minor_offset / minor).powi(2) <= 1.0
}
