//! The mosaic grid a project's targets form, read from their coordinates
//! and rotation along the camera axes, the way N.I.N.A. lays panels out.

use psf_guard_director_core::{
    framing::{plane_angle_at, Mosaic, PanelSize, TangentPlane},
    visibility::IcrsPosition,
};
use psf_stacking::ids::{ProjectId, TargetId};
use psf_stacking::ts_schema::has_column;
use rusqlite::Connection;

/// The most rows or columns a grid read from targets may have.
const MAX_GRID: u32 = 16;

/// A target of the project, where it points and how it is turned.
pub struct SourceTarget {
    pub id: TargetId,
    /// Trimmed; empty when the target has no name.
    pub name: String,
    pub center: IcrsPosition,
    /// Turned into 0 to 360; zero when the catalog stores no rotation.
    pub rotation_degrees: f64,
}

/// The project's targets that have coordinates, in id order, at most 256.
pub fn source_targets(
    connection: &Connection,
    project_row: ProjectId,
) -> rusqlite::Result<Vec<SourceTarget>> {
    let rotation = if has_column(connection, "target", "rotation") {
        "rotation"
    } else {
        "NULL"
    };
    let mut statement = connection.prepare(&format!(
        "SELECT Id, name, ra, dec, {rotation} FROM target WHERE projectid = ?1 ORDER BY Id LIMIT 256"
    ))?;
    let rows = statement.query_map([project_row], |row| {
        Ok((
            row.get::<_, TargetId>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<f64>>(2)?,
            row.get::<_, Option<f64>>(3)?,
            row.get::<_, Option<f64>>(4)?,
        ))
    })?;
    let mut targets = Vec::new();
    for row in rows {
        let (id, name, ra_hours, dec, rotation) = row?;
        let (Some(ra_hours), Some(dec)) = (ra_hours, dec) else {
            continue;
        };
        let Some((ra_degrees, dec_degrees)) =
            psf_guard_quality::astrometry::target_scheduler_coordinates(ra_hours, dec)
        else {
            continue;
        };
        targets.push(SourceTarget {
            id,
            name: name.unwrap_or_default().trim().to_owned(),
            center: IcrsPosition {
                ra_degrees,
                dec_degrees,
            },
            rotation_degrees: rotation
                .filter(|r| r.is_finite())
                .unwrap_or(0.0)
                .rem_euclid(360.0),
        });
    }
    Ok(targets)
}

/// Distinct positions along one camera axis, within `tolerance`, in order.
fn clusters(values: &[f64], tolerance: f64) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mut out: Vec<f64> = Vec::new();
    for value in sorted {
        match out.last() {
            Some(last) if (value - last).abs() <= tolerance => {}
            _ => out.push(value),
        }
    }
    out
}

/// A grid the targets form along the camera axes, with each target's cell.
pub struct Grid {
    pub center: IcrsPosition,
    /// The framing's angle the targets were placed at.
    pub angle: f64,
    pub mosaic: Mosaic,
    /// Per target, in input order: zero-based row from the top and column
    /// from the left, as Director numbers panels.
    pub cells: Vec<(u32, u32)>,
}

/// The framing's angle the targets were placed at. An activation gives each
/// panel the framing's angle turned by north's lean at its center, so read
/// back on the plane about `center` they agree on one angle. Targets that
/// share one stored angle, as N.I.N.A. and activations before per-panel
/// angles wrote them, keep it.
fn framing_angle(targets: &[SourceTarget], center: IcrsPosition) -> f64 {
    let first = targets[0].rotation_degrees;
    let uniform = targets.iter().all(|target| {
        let apart = (target.rotation_degrees - first).rem_euclid(360.0);
        apart.min(360.0 - apart) < 1e-3
    });
    if uniform {
        return first;
    }
    let base = plane_angle_at(center, targets[0].center, first);
    let mut turns: Vec<f64> = targets
        .iter()
        .map(|target| {
            let angle = plane_angle_at(center, target.center, target.rotation_degrees);
            (angle - base + 180.0).rem_euclid(360.0) - 180.0
        })
        .collect();
    turns.sort_by(f64::total_cmp);
    let middle = turns.len() / 2;
    let turn = if turns.len() % 2 == 1 {
        turns[middle]
    } else {
        (turns[middle - 1] + turns[middle]) / 2.0
    };
    (base + turn).rem_euclid(360.0)
}

/// The index of the cluster `value` falls in. `starts` holds each cluster's
/// smallest member, ascending, as `clusters` returns them.
fn cluster_index(starts: &[f64], value: f64) -> usize {
    starts
        .iter()
        .filter(|start| **start <= value)
        .count()
        .saturating_sub(1)
}

/// The mosaic grid the targets form, seen along the camera axes, when every
/// target sits on one; `None` for a lone target or scattered ones.
pub fn grid_layout(targets: &[SourceTarget], panel: Option<PanelSize>) -> Option<Grid> {
    layout(targets, panel, false)
}

// A framing draft needs a rectangle. A catalog can display just the cells
// that exist, provided they form one edge-connected set.
fn layout(targets: &[SourceTarget], panel: Option<PanelSize>, sparse: bool) -> Option<Grid> {
    if targets.len() < 2 {
        return None;
    }
    let first = &targets[0];
    let plane = TangentPlane::at(first.center).ok()?;
    let mut offsets = Vec::with_capacity(targets.len());
    for target in targets {
        offsets.push(plane.project(target.center)?);
    }
    let mean = [
        offsets.iter().map(|o| o[0]).sum::<f64>() / offsets.len() as f64,
        offsets.iter().map(|o| o[1]).sum::<f64>() / offsets.len() as f64,
    ];
    let center = plane.deproject(mean);
    // Measure the grid in the plane of the mosaic's centre, where N.I.N.A.
    // lays panels out. Seen from the first panel's plane instead, a grid far
    // from the equator bends: at +61° a 2×2 of 1.4° panels is off by 0.03°,
    // more than the tolerance, and would read as scattered targets.
    let plane = TangentPlane::at(center).ok()?;
    let mut offsets = Vec::with_capacity(targets.len());
    for target in targets {
        offsets.push(plane.project(target.center)?);
    }
    // Camera frame: up along the framing's angle, right a quarter turn on.
    let angle = framing_angle(targets, center);
    let (sin, cos) = angle.to_radians().sin_cos();
    let along_x: Vec<f64> = offsets.iter().map(|o| -o[0] * cos + o[1] * sin).collect();
    let along_y: Vec<f64> = offsets.iter().map(|o| o[0] * sin + o[1] * cos).collect();
    let tolerance = panel
        .map(|p| (p.width_degrees.min(p.height_degrees) * 0.1).max(0.02))
        .unwrap_or(0.02);
    let columns = clusters(&along_x, tolerance);
    let rows = clusters(&along_y, tolerance);
    let (rows_n, columns_n) = (rows.len() as u32, columns.len() as u32);
    if rows_n > MAX_GRID
        || columns_n > MAX_GRID
        || (!sparse && rows_n * columns_n != targets.len() as u32)
    {
        return None;
    }
    let cells: Vec<(u32, u32)> = along_y
        .iter()
        .zip(&along_x)
        .map(|(y, x)| {
            // Row 1 is the top: the largest distance up.
            let row = rows.len() - 1 - cluster_index(&rows, *y);
            (row as u32, cluster_index(&columns, *x) as u32)
        })
        .collect();
    // Clusters can count right yet leave a cell empty and another doubled.
    let mut seen = std::collections::HashSet::new();
    if !cells.iter().all(|cell| seen.insert(*cell)) {
        return None;
    }
    if sparse && cells.len() < (rows_n * columns_n) as usize {
        let mut pending = vec![cells[0]];
        seen.remove(&cells[0]);
        while let Some((row, col)) = pending.pop() {
            for other in [
                (row.saturating_sub(1), col),
                (row + 1, col),
                (row, col.saturating_sub(1)),
                (row, col + 1),
            ] {
                if seen.remove(&other) {
                    pending.push(other);
                }
            }
        }
        if !seen.is_empty() {
            return None;
        }
    }
    let overlap = match panel {
        Some(panel) => {
            let mut shares = Vec::new();
            if columns_n > 1 {
                let step = (columns.last().unwrap() - columns[0]) / f64::from(columns_n - 1);
                shares.push(1.0 - step / panel.width_degrees);
            }
            if rows_n > 1 {
                let step = (rows.last().unwrap() - rows[0]) / f64::from(rows_n - 1);
                shares.push(1.0 - step / panel.height_degrees);
            }
            shares
                .into_iter()
                .fold(None, |acc: Option<f64>, s| {
                    Some(acc.map_or(s, |a| a.min(s)))
                })
                .map(|s| (s * 100.0).round().clamp(0.0, 90.0) as u32)
                .unwrap_or(20)
        }
        None => 0,
    };
    Some(Grid {
        center,
        angle,
        mosaic: Mosaic {
            rows: rows_n,
            columns: columns_n,
            overlap_percent: overlap,
        },
        cells,
    })
}

/// One panel of a mosaic a project's targets form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredPanel {
    pub target_id: TargetId,
    /// One-based, row 1 at the top and column 1 at the left.
    pub row: u32,
    pub column: u32,
}

/// The panels of the mosaic grid a Target Scheduler project's targets form,
/// read from their coordinates and rotation the way a framing draft is
/// imported. `None` when the targets are one or form no grid.
pub fn inferred_mosaic(
    connection: &Connection,
    project_row: ProjectId,
) -> rusqlite::Result<Option<Vec<InferredPanel>>> {
    inferred_cells(connection, project_row, false)
}

pub(crate) fn inferred_cells(
    connection: &Connection,
    project_row: ProjectId,
    sparse: bool,
) -> rusqlite::Result<Option<Vec<InferredPanel>>> {
    let targets = source_targets(connection, project_row)?;
    let Some(grid) = layout(&targets, None, sparse) else {
        return Ok(None);
    };
    Ok(Some(
        targets
            .iter()
            .zip(grid.cells)
            .map(|(target, (row, column))| InferredPanel {
                target_id: target.id,
                row: row + 1,
                column: column + 1,
            })
            .collect(),
    ))
}
