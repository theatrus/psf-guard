//! Take a Target Scheduler project's targets and exposure plans in as the
//! Director's own framing and plan drafts, once, when the project has none.
//! What N.I.N.A. already knows about a project is its plan; the operator
//! should open the workspace to find it there, not retype it.

use super::plan::Templates;
use super::*;
use psf_guard_director_core::{
    framing::{
        name_pattern_of, panel_names_in, plane_angle_at, Layout, Mosaic, PanelSize, TangentPlane,
    },
    visibility::IcrsPosition,
};
use psf_guard_director_meta::{
    draft_import::DraftImport,
    framing::FramingDraft,
    plan::{Contribution, Goal, Objective, PlanDraft, TemplateChoice},
};
use rusqlite::Connection;
use std::collections::BTreeMap;

const DEFAULT_SURVEY: &str = "dss2_color";
const MAX_GRID: u32 = 16;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Imported {
    pub framing: bool,
    pub plan: bool,
    /// How many separate targets the project held when they were not one
    /// framing; the drafts then frame the first alone. Zero otherwise.
    pub separate_targets: usize,
}

struct SourceTarget {
    id: i64,
    name: String,
    center: IcrsPosition,
    rotation_degrees: f64,
}

pub(super) fn has_column(connection: &Connection, table: &str, column: &str) -> bool {
    connection
        .prepare(&format!("SELECT {column} FROM {table} LIMIT 0"))
        .is_ok()
}

fn source_priority(connection: &Connection, project_row: i64) -> Result<u32, StoreError> {
    // TS Low/Normal/High are 0/1/2, with higher values preferred. Do not
    // introduce a filter priority from alphabetical bandpass ordering.
    if !has_column(connection, "project", "priority") {
        return Ok(1);
    }
    let priority = connection.query_row(
        "SELECT priority FROM project WHERE Id=?1",
        [project_row],
        |row| row.get::<_, Option<i64>>(0),
    )?;
    Ok(priority.filter(|p| (0..=2).contains(p)).unwrap_or(1) as u32)
}

fn source_targets(
    connection: &Connection,
    project_row: i64,
) -> Result<Vec<SourceTarget>, StoreError> {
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
            row.get::<_, i64>(0)?,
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
            crate::astrometry::target_scheduler_coordinates(ra_hours, dec)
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

/// One band at one exposure length in a plan taken in from Target
/// Scheduler, so far: the template of its plan asking for the most frames,
/// and the most frames any of its plans asks for.
struct Length {
    template: usize,
    exposure: f64,
    desired: u32,
}

/// Exposure lengths compare to the millisecond.
fn length_key(exposure: f64) -> i64 {
    (exposure * 1000.0).round() as i64
}

/// The purpose of each of a band's exposure lengths, shortest first: one
/// length is for faint detail; of two or more, the shortest is for
/// unsaturated stars and the rest for faint detail.
pub(super) fn length_purposes(lengths: usize) -> impl Iterator<Item = &'static str> {
    (0..lengths).map(move |i| {
        if lengths > 1 && i == 0 {
            "unsaturated_stars"
        } else {
            "faint_detail"
        }
    })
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
struct Grid {
    center: IcrsPosition,
    /// The framing's angle the targets were placed at.
    angle: f64,
    mosaic: Mosaic,
    /// Per target, in input order: zero-based row from the top and column
    /// from the left, as Director numbers panels.
    cells: Vec<(u32, u32)>,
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
fn grid_layout(targets: &[SourceTarget], panel: Option<PanelSize>) -> Option<Grid> {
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
    if rows_n * columns_n != targets.len() as u32 || rows_n > MAX_GRID || columns_n > MAX_GRID {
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

/// The mosaic grid the targets form, seen along the camera axes: rows by
/// columns when every target sits on one, else a single panel.
fn infer_layout(targets: &[SourceTarget], panel: Option<PanelSize>) -> (IcrsPosition, Mosaic, f64) {
    match grid_layout(targets, panel) {
        Some(grid) => (grid.center, grid.mosaic, grid.angle),
        None => (
            targets[0].center,
            Mosaic {
                rows: 1,
                columns: 1,
                overlap_percent: 20,
            },
            targets[0].rotation_degrees,
        ),
    }
}

/// Gives a grid read from Target Scheduler's targets the names those
/// targets have, and answers the target's name they share: `M31 Panel 1`
/// to `M31 Panel 4` are the panels `Panel 1` to `Panel 4` of `M31`. The
/// planner then calls each panel what Target Scheduler calls its target,
/// and activation, which writes the target's name, a space and the panel's
/// name, writes the names the targets already have.
///
/// A panel whose target adds only the panel's own id (`M31 r1c2`) gets no
/// name, since its id is its name already. `None`, and no names, when the
/// targets form no grid or their names do not say what the panels are
/// called ([`panel_names_in`]).
fn name_panels(
    targets: &[SourceTarget],
    panel: Option<PanelSize>,
    layout: &mut Layout,
) -> Option<String> {
    let grid = grid_layout(targets, panel)?;
    let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
    let (target_name, panel_names) = panel_names_in(&names)?;
    let mut named = layout.clone();
    for ((row, column), name) in grid.cells.iter().zip(panel_names) {
        let id = format!("r{}c{}", row + 1, column + 1);
        let placed = named.panels.iter_mut().find(|p| p.id == id)?;
        placed.name = (name != id).then_some(name);
    }
    if named.panels.iter().all(|panel| panel.name.is_none()) {
        return None;
    }
    // Panels added later go on from these names, when one pattern made
    // them all.
    named.name_pattern = pattern_of_names(&named);
    named.validate().ok()?;
    *layout = named;
    Some(target_name)
}

/// The pattern that makes every panel's name in `layout`, when each panel
/// has a name and one pattern makes them all.
fn pattern_of_names(layout: &Layout) -> Option<String> {
    let given: Vec<&str> = layout
        .panels
        .iter()
        .filter_map(|panel| panel.name.as_deref())
        .collect();
    (given.len() == layout.panels.len())
        .then(|| name_pattern_of(&given))
        .flatten()
}

/// The pattern a followed plan names later panels by, once Target
/// Scheduler's targets are read again. A pattern a person chose, which is
/// one the stored names did not make, stays. Any other pattern was read
/// from the targets' names, so it is read from them again: targets renamed
/// from `Panel 1` and `Panel 2` to `A` and `B` name the next panel `C`, and
/// targets renamed to names no one pattern makes leave the plan without a
/// pattern.
fn pattern_after_refresh(stored: &Layout, read: &Layout) -> Option<String> {
    match &stored.name_pattern {
        Some(chosen) if pattern_of_names(stored).as_ref() != Some(chosen) => Some(chosen.clone()),
        _ => read.name_pattern.clone(),
    }
}

/// One panel of a mosaic a project's targets form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InferredPanel {
    pub target_id: i64,
    /// One-based, row 1 at the top and column 1 at the left.
    pub row: u32,
    pub column: u32,
}

/// The panels of the mosaic grid a Target Scheduler project's targets form,
/// read from their coordinates and rotation the way a framing draft is
/// imported. `None` when the targets are one or form no grid.
pub(crate) fn inferred_mosaic(
    connection: &Connection,
    project_row: i64,
) -> Result<Option<Vec<InferredPanel>>, StoreError> {
    let targets = source_targets(connection, project_row)?;
    let Some(grid) = grid_layout(&targets, None) else {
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

/// Whether the targets are one framing: a single target, or panels of one
/// mosaic grid. Separate targets are not, and Director plans one framing per
/// project.
fn forms_one_framing(targets: &[SourceTarget], panel: Option<PanelSize>) -> bool {
    if targets.len() < 2 {
        return true;
    }
    let (_, mosaic, _) = infer_layout(targets, panel);
    mosaic.rows * mosaic.columns == targets.len() as u32
}

/// A name for the whole: what the targets' names share, else the first.
fn shared_name(targets: &[SourceTarget], project_name: &str) -> String {
    let names: Vec<&str> = targets
        .iter()
        .map(|t| t.name.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    let candidate = match names.first() {
        None => project_name.to_owned(),
        Some(first) if names.len() == 1 => (*first).to_owned(),
        Some(first) => {
            let mut prefix = first.len();
            for name in &names[1..] {
                prefix = first
                    .char_indices()
                    .zip(name.chars())
                    .take_while(|((_, a), b)| a == b)
                    .last()
                    .map(|((i, c), _)| i + c.len_utf8())
                    .unwrap_or(0)
                    .min(prefix);
            }
            // Panels share whole words, not a cut one: "Heart r1c1" and
            // "Heart r1c2" name "Heart", not "Heart r1c".
            let shared = if prefix < first.len() {
                first[..prefix]
                    .rfind([' ', '-', '_', ':', '#'])
                    .map(|at| &first[..at])
                    .unwrap_or("")
            } else {
                first
            };
            let shared = shared.trim_end_matches([' ', '-', '_', ':', '#']).trim();
            if shared.len() >= 3 {
                shared.to_owned()
            } else {
                project_name.to_owned()
            }
        }
    };
    candidate
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A Target Scheduler project's targets and exposure plans read as drafts,
/// before the store sees them. Reading needs no store gate.
#[derive(Default)]
pub(super) struct Drafts {
    pub framing: Option<FramingDraft>,
    pub plan: Option<PlanDraft>,
    /// As in [`Imported`].
    pub separate_targets: usize,
    /// Exposure plans left out, and why.
    pub warnings: Vec<String>,
    /// Lengths under a second left out beside a longer one of their band,
    /// such as "B 0.4 s": flats or test frames taken as lights.
    pub test_frames: Vec<String>,
}

/// How a band's exposure plans become objectives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Split {
    /// One objective per band, as an import and the plan that follows its
    /// project make it: Planning never grows objectives on its own.
    Band,
    /// One per band and exposure length, for taking Target Scheduler's
    /// values: a second length made in N.I.N.A. joins the plan.
    Length,
}

/// Which drafts a project has none of yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Missing {
    pub framing: bool,
    pub plan: bool,
}

/// The project drafts are read for: the rig, Director's project id, the
/// Target Scheduler project's row and its name.
#[derive(Clone, Copy)]
pub(super) struct DraftProject<'a> {
    pub rig: Uuid,
    pub project_id: Uuid,
    pub project_row: i64,
    pub project_name: &'a str,
}

/// Read the drafts a project would take in: a framing draft from the
/// targets and a plan draft from the exposure plans, each only when missing.
/// `panel` is the rig's field, when its optics are known; `templates` are
/// the database's, read once for all its projects. Without them no plan
/// draft is read.
pub(super) fn read_drafts(
    connection: &Connection,
    templates: Option<&Templates>,
    project: DraftProject<'_>,
    panel: Option<PanelSize>,
    missing: Missing,
    split: Split,
) -> Result<Drafts, StoreError> {
    let DraftProject {
        rig,
        project_id,
        project_row,
        project_name,
    } = project;
    let mut drafts = Drafts::default();
    let missing = Missing {
        plan: missing.plan && templates.is_some(),
        ..missing
    };
    if !missing.framing && !missing.plan {
        return Ok(drafts);
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut targets = source_targets(connection, project_row)?;
    if targets.is_empty() {
        return Ok(drafts);
    }
    // Separate targets that are not one mosaic: Director plans one framing
    // per project, so the draft is the first target alone. Merging the
    // others' exposure plans into it would raise its desired counts.
    let one_framing = forms_one_framing(&targets, panel);
    if !one_framing {
        drafts.separate_targets = targets.len();
        targets.truncate(1);
    }
    if missing.framing {
        // The grid Target Scheduler's targets form, as the panels it makes.
        let (center, mosaic, angle) = infer_layout(&targets, panel);
        let mut layout = Layout::grid(mosaic);
        let target_name = name_panels(&targets, panel, &mut layout)
            .unwrap_or_else(|| shared_name(&targets, project_name));
        let extent = panel.map(|p| {
            let (across, up) = layout.span();
            (p.width_degrees * across, p.height_degrees * up)
        });
        let view_fov = extent
            .map(|(w, h)| (w.max(h * 4.0 / 3.0) * 1.6).clamp(0.5, 40.0))
            .unwrap_or(4.0);
        drafts.framing = Some(FramingDraft {
            project_id,
            revision: 0,
            target_name,
            center,
            position_angle_degrees: angle,
            layout,
            panel_rig_id: panel.is_some().then_some(rig),
            panel,
            shown_rig_ids: vec![],
            survey_id: DEFAULT_SURVEY.to_owned(),
            view_fov_degrees: view_fov,
            updated_at_ms: now_ms,
            rig_framings: vec![],
            layout_revision: 0,
        });
    }
    if let Some(templates) = templates.filter(|_| missing.plan) {
        let priority = source_priority(connection, project_row)?;
        let enabled = if has_column(connection, "exposureplan", "enabled") {
            "COALESCE(e.enabled, 1) = 1"
        } else {
            "1 = 1"
        };
        // With separate targets, only the first target's plans: the draft
        // frames that target alone.
        let only_target = if one_framing {
            None
        } else {
            Some(targets[0].id)
        };
        let mut statement = connection.prepare(&format!(
            "SELECT e.exposureTemplateId, e.exposure, e.desired FROM exposureplan e
             JOIN target t ON t.Id = e.targetid
             WHERE t.projectid = ?1 AND (?2 IS NULL OR t.Id = ?2) AND {enabled} ORDER BY e.Id LIMIT 1024"
        ))?;
        let rows = statement
            .query_map(rusqlite::params![project_row, only_target], |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<f64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // Each band's plans by exposure length: the frames a panel wants is
        // the most any plan at that length asks for, since Director counts
        // per panel, and the template is that of the plan asking for the
        // most. `split` says whether they make one objective per band or one
        // per length.
        let mut by_length: BTreeMap<(String, i64), Length> = BTreeMap::new();
        let mut left_out = std::collections::BTreeSet::new();
        for (template_id, exposure, desired) in rows {
            let Some(index) =
                template_id.and_then(|id| templates.usable.iter().position(|t| t.id == id))
            else {
                if let Some(unusable) =
                    template_id.and_then(|id| templates.unusable.iter().find(|t| t.id == id))
                    && left_out.insert(unusable.id)
                {
                    drafts.warnings.push(format!(
                        "{project_name}: exposure plans with template {} were left out, because its Moon avoidance settings are outside what Director supports.",
                        unusable.name
                    ));
                }
                continue;
            };
            let template = &templates.usable[index];
            let exposure = exposure
                .filter(|e| e.is_finite() && *e > 0.0)
                .unwrap_or(template.default_exposure)
                .max(0.001);
            let desired = desired.unwrap_or(0).clamp(0, 100_000) as u32;
            let length = by_length
                .entry((template.bandpass.id.clone(), length_key(exposure)))
                .or_insert(Length {
                    template: index,
                    exposure,
                    desired: 0,
                });
            if desired > length.desired {
                length.template = index;
                length.desired = desired;
            }
        }
        // Each band's lengths, shortest first.
        let mut bands: BTreeMap<String, Vec<Length>> = BTreeMap::new();
        for ((bandpass_id, _), length) in by_length {
            bands.entry(bandpass_id).or_default().push(length);
        }
        let mut objectives = Vec::new();
        let mut contributions = Vec::new();
        for (bandpass_id, mut lengths) in bands {
            let parts: Vec<(Length, &str)> = match split {
                // One objective per band: the template and length of its
                // main plan (one of at least a second, then the one asking
                // for most frames, then the longest), and the most frames
                // any of its plans asks for. A short plan made first (flats
                // or test frames taken as lights) never sets them.
                Split::Band => {
                    let desired = lengths.iter().map(|l| l.desired).max().unwrap_or(0);
                    lengths
                        .into_iter()
                        .max_by_key(|l| (l.exposure >= 1.0, l.desired, l.exposure.to_bits()))
                        .filter(|_| desired > 0)
                        .map(|main| vec![(Length { desired, ..main }, "faint_detail")])
                        .unwrap_or_default()
                }
                // One objective per length that asks for frames; a length
                // under a second beside a longer one is test frames.
                Split::Length => {
                    lengths.retain(|l| l.desired > 0);
                    if lengths.iter().any(|l| l.exposure >= 1.0) {
                        for short in lengths.iter().filter(|l| l.exposure < 1.0) {
                            drafts.test_frames.push(format!(
                                "{} {} s",
                                templates.usable[short.template].filter_name, short.exposure
                            ));
                        }
                        lengths.retain(|l| l.exposure >= 1.0);
                    }
                    let purposes = length_purposes(lengths.len());
                    lengths.into_iter().zip(purposes).collect()
                }
            };
            for (length, purpose) in parts {
                let (index, exposure, desired) = (length.template, length.exposure, length.desired);
                let template = &templates.usable[index];
                let objective = Objective {
                    id: Uuid::new_v4(),
                    bandpass_id: bandpass_id.clone(),
                    purpose: purpose.to_owned(),
                    goal: Goal::Frames { value: desired },
                    priority,
                };
                contributions.push(Contribution {
                    id: Uuid::new_v4(),
                    objective_id: objective.id,
                    rig_id: rig,
                    template: TemplateChoice {
                        template_guid: template.guid,
                        template_id: Some(template.id),
                        name: template.name.clone(),
                        filter_name: template.filter_name.clone(),
                        gain: template.gain,
                        offset: template.offset,
                        bin: template.bin,
                        readout_mode: template.readout_mode,
                        moon: Some(template.moon.clone()),
                        dither_every: template.dither_every,
                    },
                    exposure_seconds: exposure,
                    panel_ids: vec![],
                    enabled: true,
                    goal: None,
                });
                objectives.push(objective);
            }
        }
        if !objectives.is_empty() {
            drafts.plan = Some(PlanDraft {
                project_id,
                revision: 0,
                objectives,
                contributions,
                updated_at_ms: now_ms,
            });
        }
    }
    Ok(drafts)
}

/// Import once: save each draft under `project_id` only while the project
/// has none, so a draft the operator saved meanwhile is never replaced.
/// `source` names the project read; drafts the import made alone are
/// recorded against it, so the plan follows it until someone edits it.
pub(super) fn save_drafts(
    store: &mut MetaStore,
    project_id: Uuid,
    drafts: Drafts,
    source: Option<(Uuid, Uuid)>,
) -> Result<Imported, StoreError> {
    let mut imported = Imported::default();
    let mut revisions = (0, 0);
    if let Some(mut framing) = drafts.framing {
        framing.project_id = project_id;
        match store.save_framing_draft(&framing, 0) {
            Ok(saved) => {
                imported.framing = true;
                revisions.0 = saved.layout_revision;
            }
            Err(StoreError::Conflict) => {}
            Err(error) => return Err(error),
        }
    }
    if let Some(mut plan) = drafts.plan {
        plan.project_id = project_id;
        match store.save_plan_draft(&plan, 0) {
            Ok(saved) => {
                imported.plan = true;
                revisions.1 = saved.revision;
            }
            Err(StoreError::Conflict) => {}
            Err(error) => return Err(error),
        }
    }
    if let Some((catalog_id, source_project_guid)) = source
        && (imported.framing || imported.plan)
    {
        // A draft saved here before the import is the operator's: then the
        // plan does not follow.
        let theirs = (!imported.framing && store.framing_draft(project_id)?.is_some())
            || (!imported.plan && store.plan_draft(project_id)?.is_some());
        if !theirs {
            store.record_draft_import(&DraftImport {
                project_id,
                catalog_id,
                source_project_guid,
                framing_revision: revisions.0,
                plan_revision: revisions.1,
            })?;
        }
    }
    if imported.framing || imported.plan {
        imported.separate_targets = drafts.separate_targets;
    }
    Ok(imported)
}

/// A plan that follows its Target Scheduler project: the import's record
/// and the drafts it saved, untouched since. A framing's revision counts by
/// its layout: choosing another survey or view width is no edit.
pub(super) struct Follow {
    record: DraftImport,
    framing: Option<FramingDraft>,
    plan: Option<PlanDraft>,
}

/// Whether a linked plan follows this source project: imported from it,
/// never activated, and its drafts still at the revisions the import saved.
/// Once someone saves a draft here or activates the plan, it is theirs.
pub(super) fn following(
    store: &MetaStore,
    project: Uuid,
    catalog: Uuid,
    source: Uuid,
) -> Option<Follow> {
    let record = store.draft_import(project).ok()??;
    if record.catalog_id != catalog || record.source_project_guid != source {
        return None;
    }
    if !matches!(store.activation(project), Ok(None)) {
        return None;
    }
    let framing = store.framing_draft(project).ok()?;
    let plan = store.plan_draft(project).ok()?;
    untouched(&record, framing.as_ref(), plan.as_ref()).then_some(Follow {
        record,
        framing,
        plan,
    })
}

/// Whether a plan's drafts are still at the revisions its import saved: a
/// framing by its layout, and a missing draft as revision 0.
fn untouched(
    record: &DraftImport,
    framing: Option<&FramingDraft>,
    plan: Option<&PlanDraft>,
) -> bool {
    framing.map_or(0, |f| f.layout_revision) == record.framing_revision
        && plan.map_or(0, |p| p.revision) == record.plan_revision
}

/// Whether a plan that was never activated still has the drafts its Target
/// Scheduler import saved: an import is recorded, and neither the plan nor
/// the framing's layout has been saved here since. One primary-key read;
/// the caller has already read the activation record.
pub(super) fn follows_import(
    store: &MetaStore,
    project: Uuid,
    framing: &FramingDraft,
    plan: &PlanDraft,
) -> bool {
    matches!(store.draft_import(project), Ok(Some(record))
        if untouched(&record, Some(framing), Some(plan)))
}

/// Give a plan read again the ids its last import had, band and purpose
/// by band and purpose, so an unchanged plan reads the same and a changed
/// one keeps its objectives.
fn keep_ids(stored: Option<&PlanDraft>, plan: &mut PlanDraft) {
    let Some(stored) = stored else {
        return;
    };
    let mut used = std::collections::BTreeSet::new();
    for objective in &mut plan.objectives {
        let Some(old) = stored.objectives.iter().find(|o| {
            o.bandpass_id == objective.bandpass_id
                && o.purpose == objective.purpose
                && !used.contains(&o.id)
        }) else {
            continue;
        };
        used.insert(old.id);
        let read = objective.id;
        objective.id = old.id;
        for contribution in plan
            .contributions
            .iter_mut()
            .filter(|c| c.objective_id == read)
        {
            contribution.objective_id = old.id;
            if let Some(was) = stored
                .contributions
                .iter()
                .find(|c| c.objective_id == old.id && c.rig_id == contribution.rig_id)
            {
                contribution.id = was.id;
            }
        }
    }
}

/// Take a followed plan's project in again. Each draft saves under the
/// revision the import left; one that reads the same is not saved again. A
/// save made here meanwhile wins, and the plan stops following. Answers
/// whether a draft changed.
pub(super) fn refresh_drafts(
    store: &mut MetaStore,
    follow: Follow,
    drafts: Drafts,
) -> Result<bool, StoreError> {
    let Follow {
        mut record,
        framing: stored_framing,
        plan: stored_plan,
    } = follow;
    let project_id = record.project_id;
    // Activated since the listing chose to follow it: an activated plan
    // stops following, and keeps its drafts.
    if store.activation(project_id)?.is_some() {
        store.forget_draft_import(project_id)?;
        return Ok(false);
    }
    let mut changed = false;
    if let Some(mut framing) = drafts.framing {
        framing.project_id = project_id;
        // How the person looks at it stays theirs, and so do the edits that
        // change nothing activation writes: locks (with a locked panel's
        // shot geometry), the minimum overlap and a pattern chosen here for
        // naming later panels. They leave the plan following, so a refresh
        // must not drop them. What the panels are called is read from
        // Target Scheduler's targets each time, and so is a pattern that
        // was read from their names: a panel named here stops the plan
        // following.
        if let Some(stored) = &stored_framing {
            framing.survey_id = stored.survey_id.clone();
            framing.view_fov_degrees = stored.view_fov_degrees;
            framing.shown_rig_ids = stored.shown_rig_ids.clone();
            framing.layout.min_overlap_percent = stored.layout.min_overlap_percent;
            framing.layout.name_pattern = pattern_after_refresh(&stored.layout, &framing.layout);
            // A locked panel Target Scheduler no longer has is the plan's
            // own to keep: it stops following rather than lose it.
            if stored
                .layout
                .panels
                .iter()
                .any(|panel| panel.locked && framing.layout.panel(&panel.id).is_none())
            {
                store.forget_draft_import(project_id)?;
                return Ok(false);
            }
            for panel in &mut framing.layout.panels {
                if let Some(kept) = stored.layout.panel(&panel.id) {
                    panel.locked = kept.locked;
                    panel.unlocked_by_hand = kept.unlocked_by_hand;
                    panel.measured = kept.measured.clone().filter(|_| kept.locked);
                }
            }
        }
        let expected = stored_framing.as_ref().map_or(0, |stored| stored.revision);
        match store.save_framing_draft(&framing, expected) {
            Ok(saved) => {
                changed |= saved.revision != expected;
                record.framing_revision = saved.layout_revision;
            }
            // A save made here meanwhile, or Target Scheduler moving a panel
            // the plan has locked: the plan keeps its own and stops
            // following.
            Err(StoreError::Conflict | StoreError::InvalidInput) => {
                store.forget_draft_import(project_id)?;
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
    if let Some(mut plan) = drafts.plan {
        plan.project_id = project_id;
        keep_ids(stored_plan.as_ref(), &mut plan);
        match store.save_plan_draft(&plan, record.plan_revision) {
            Ok(saved) => {
                changed |= saved.revision != record.plan_revision;
                record.plan_revision = saved.revision;
            }
            Err(StoreError::Conflict) => {
                store.forget_draft_import(project_id)?;
                return Ok(changed);
            }
            Err(error) => return Err(error),
        }
    }
    if changed {
        store.record_draft_import(&record)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_ts_priority_preserves_low_normal_high_without_inventing_values() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE project(Id INTEGER PRIMARY KEY); INSERT INTO project VALUES(1)",
        )
        .unwrap();
        assert_eq!(source_priority(&db, 1).unwrap(), 1);
        db.execute_batch("ALTER TABLE project ADD COLUMN priority INTEGER")
            .unwrap();
        assert_eq!(source_priority(&db, 1).unwrap(), 1);
        for (priority, expected) in [(0, 0), (1, 1), (2, 2), (-1, 1), (999, 1)] {
            db.execute("UPDATE project SET priority=?1", [priority])
                .unwrap();
            assert_eq!(source_priority(&db, 1).unwrap(), expected);
        }
    }

    fn target(name: &str, ra: f64, dec: f64, rotation: f64) -> SourceTarget {
        SourceTarget {
            id: 0,
            name: name.into(),
            center: IcrsPosition {
                ra_degrees: ra,
                dec_degrees: dec,
            },
            rotation_degrees: rotation,
        }
    }

    #[test]
    fn a_mosaic_far_from_the_equator_still_reads_as_its_grid() {
        // Askar107PHQ's Heart Mosaic, as N.I.N.A. laid it out: a 2×2 at +61°
        // (RA in Target Scheduler hours, times 15). From the first panel's
        // plane the columns bend by 0.03°; from the centre's they line up.
        let targets = [
            target(
                "Heart and Soul Nebula Panel 1",
                2.645_499_681_489_58 * 15.0,
                61.832_231_223_272_4,
                0.0,
            ),
            target(
                "Heart and Soul Nebula Panel 2",
                2.442_450_009_872_69 * 15.0,
                61.832_231_223_272_4,
                0.0,
            ),
            target(
                "Heart and Soul Nebula Panel 3",
                2.642_430_289_441_8 * 15.0,
                60.871_626_084_609_4,
                0.0,
            ),
            target(
                "Heart and Soul Nebula Panel 4",
                2.445_519_401_920_46 * 15.0,
                60.871_626_084_609_4,
                0.0,
            ),
        ];
        let (center, mosaic, _) = infer_layout(&targets, None);
        assert_eq!((mosaic.rows, mosaic.columns), (2, 2));
        assert!((center.dec_degrees - 61.35).abs() < 0.05, "{center:?}");
    }

    #[test]
    fn a_grid_read_from_targets_takes_the_names_the_targets_have() {
        let panel = Some(PanelSize {
            width_degrees: 2.0,
            height_degrees: 1.5,
        });
        let grid = |targets: &[SourceTarget]| {
            let (_, mosaic, _) = infer_layout(targets, panel);
            Layout::grid(mosaic)
        };
        let names = |layout: &Layout| {
            layout
                .panels
                .iter()
                .map(|p| (p.id.clone(), p.name.clone().unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        // A 2×2 named as N.I.N.A.'s framing assistant names it, stored out
        // of order: east is the camera's left, so the larger right
        // ascension is column 1, and north is row 1.
        let numbered = [
            target("Lantern Panel 4", 36.4, -0.6, 0.0),
            target("Lantern Panel 1", 38.0, 0.6, 0.0),
            target("Lantern Panel 3", 38.0, -0.6, 0.0),
            target("Lantern Panel 2", 36.4, 0.6, 0.0),
        ];
        let mut layout = grid(&numbered);
        assert_eq!(
            name_panels(&numbered, panel, &mut layout).as_deref(),
            Some("Lantern")
        );
        assert_eq!(
            names(&layout),
            [
                ("r1c1".to_owned(), "Panel 1".to_owned()),
                ("r1c2".to_owned(), "Panel 2".to_owned()),
                ("r2c1".to_owned(), "Panel 3".to_owned()),
                ("r2c2".to_owned(), "Panel 4".to_owned()),
            ]
        );
        // A panel added later is named on from these.
        assert_eq!(layout.name_pattern.as_deref(), Some("Panel {n}"));
        assert!(layout.validate().is_ok());

        // Names someone typed: no pattern makes them.
        let typed = [
            target("Lantern Core", 38.0, 0.0, 0.0),
            target("Lantern West wing", 36.4, 0.0, 0.0),
        ];
        let mut layout = grid(&typed);
        assert_eq!(
            name_panels(&typed, panel, &mut layout).as_deref(),
            Some("Lantern")
        );
        assert_eq!(
            names(&layout),
            [
                ("r1c1".to_owned(), "Core".to_owned()),
                ("r1c2".to_owned(), "West wing".to_owned())
            ]
        );
        assert_eq!(layout.name_pattern, None);

        // Targets called by their panels' ids need no names, and names
        // that share no whole word give none: the layout stays as it was.
        for plain in [
            [
                target("Lantern r1c1", 38.0, 0.0, 0.0),
                target("Lantern r1c2", 36.4, 0.0, 0.0),
            ],
            [
                target("Lantern-1", 38.0, 0.0, 0.0),
                target("Lantern-2", 36.4, 0.0, 0.0),
            ],
        ] {
            let mut layout = grid(&plain);
            assert_eq!(name_panels(&plain, panel, &mut layout), None);
            assert_eq!(layout, grid(&plain));
        }
        // A target called by another panel's id keeps that as its name.
        let crossed = [
            target("Lantern r1c2", 38.0, 0.0, 0.0),
            target("Lantern r1c1", 36.4, 0.0, 0.0),
        ];
        let mut layout = grid(&crossed);
        assert!(name_panels(&crossed, panel, &mut layout).is_some());
        assert_eq!(
            names(&layout),
            [
                ("r1c1".to_owned(), "r1c2".to_owned()),
                ("r1c2".to_owned(), "r1c1".to_owned())
            ]
        );
    }

    #[test]
    fn a_followed_plan_reads_its_pattern_again_unless_a_person_chose_it() {
        let layout = |names: [Option<&str>; 2], pattern: Option<&str>| {
            let mut layout = Layout::grid(Mosaic {
                rows: 1,
                columns: 2,
                overlap_percent: 20,
            });
            for (panel, name) in layout.panels.iter_mut().zip(names) {
                panel.name = name.map(str::to_owned);
            }
            layout.name_pattern = pattern.map(str::to_owned);
            layout
        };
        let numbered = layout([Some("Panel 1"), Some("Panel 2")], Some("Panel {n}"));
        let lettered = layout([Some("A"), Some("B")], Some("{a}"));
        let typed = layout([Some("Core"), Some("West wing")], None);
        let by_id = layout([None, None], None);

        // Read from the targets' names: read again after a rename there.
        assert_eq!(
            pattern_after_refresh(&numbered, &lettered).as_deref(),
            Some("{a}")
        );
        assert_eq!(pattern_after_refresh(&numbered, &typed), None);
        assert_eq!(pattern_after_refresh(&numbered, &by_id), None);
        assert_eq!(
            pattern_after_refresh(&typed, &numbered).as_deref(),
            Some("Panel {n}")
        );
        // Nothing renamed: the pattern stays.
        assert_eq!(
            pattern_after_refresh(&numbered, &numbered).as_deref(),
            Some("Panel {n}")
        );

        // Chosen here for later panels, while the names follow another
        // pattern or none: it stays, whatever the targets are called.
        let chosen_over_ids = layout([None, None], Some("Panel {n}"));
        let chosen_over_typed = layout([Some("Core"), Some("West wing")], Some("Field {n}"));
        let chosen_over_numbered = layout([Some("Panel 1"), Some("Panel 2")], Some("{a}"));
        for read in [&numbered, &lettered, &typed, &by_id] {
            assert_eq!(
                pattern_after_refresh(&chosen_over_ids, read).as_deref(),
                Some("Panel {n}")
            );
            assert_eq!(
                pattern_after_refresh(&chosen_over_typed, read).as_deref(),
                Some("Field {n}")
            );
            assert_eq!(
                pattern_after_refresh(&chosen_over_numbered, read).as_deref(),
                Some("{a}")
            );
        }
    }

    #[test]
    fn a_row_of_targets_reads_as_a_one_by_n_mosaic_with_its_overlap() {
        // Two panels 2° wide stepping 1.6° along RA at the equator: 20% overlap.
        let targets = [
            target("Heart r1c1", 38.0, 0.0, 0.0),
            target("Heart r1c2", 36.4, 0.0, 0.0),
        ];
        let panel = PanelSize {
            width_degrees: 2.0,
            height_degrees: 1.5,
        };
        let (center, mosaic, _) = infer_layout(&targets, Some(panel));
        assert_eq!(
            (mosaic.rows, mosaic.columns, mosaic.overlap_percent),
            (1, 2, 20)
        );
        assert!((center.ra_degrees - 37.2).abs() < 1e-3, "{center:?}");
        assert_eq!(shared_name(&targets, "Heart Nebula"), "Heart");
        // Without a panel size the grid still counts, the overlap does not.
        let (_, loose, _) = infer_layout(&targets, None);
        assert_eq!(
            (loose.rows, loose.columns, loose.overlap_percent),
            (1, 2, 0)
        );
        // Targets that form no grid fall back to one panel at the first.
        let scattered = [
            target("A", 10.0, 0.0, 0.0),
            target("B", 12.0, 3.0, 0.0),
            target("C", 20.0, -5.0, 0.0),
        ];
        let (first, single, _) = infer_layout(&scattered, Some(panel));
        assert_eq!((single.rows, single.columns), (1, 1));
        assert_eq!(first.ra_degrees, 10.0);
        assert_eq!(shared_name(&scattered, "Scattered"), "Scattered");
        assert_eq!(shared_name(&scattered[..1], "X"), "A");
    }
}
