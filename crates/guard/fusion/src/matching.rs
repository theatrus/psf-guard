//! Which projects of other catalogs show the same sky, and which of their
//! targets are the same one. A person confirms both before a fused project
//! is made from them.

use crate::model::{FusedProjectDraft, FusedTargetDraft, TargetMember};
use crate::sources::{Rig, RigTarget};
use psf_guard_api::error::AppError;
use psf_guard_stack_preview::host::StackCatalogs;
use psf_stacking::fuse::Cover;
use psf_stacking::ids::{DatabaseId, ProjectId};
use psf_stacking::ts_schema::has_column;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

/// How far apart two rigs may point, in degrees, for their targets to be
/// suggested as one.
const NEAR_DEGREES: f64 = 1.0;

/// A project that could be fused with another.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "FusionCandidate")]
pub struct Candidate {
    pub catalog: DatabaseId,
    pub catalog_name: String,
    pub project_id: ProjectId,
    /// The project's GUID. A project without one cannot be fused until its
    /// database's GUIDs are filled in.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<String>,
    pub project_name: String,
    /// Whether it is the same project as the one asked about, copied to
    /// another database.
    pub same_project: bool,
    /// How far its nearest target is from one of the project's, in degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub apart_degrees: Option<f64>,
    pub frames: u32,
    /// How many of them the project asked about has too. Copies of frames
    /// add nothing, so a project with any cannot be fused with it.
    pub shared_frames: usize,
}

/// A project and its targets, as [`listed`] reads them.
struct Listed {
    guid: Option<String>,
    name: String,
    frames: u32,
    targets: Vec<(Option<String>, Position)>,
}

/// Where a target is, in degrees, if its row says.
type Position = Option<(f64, f64)>;

/// The projects of every catalog that have frames of the same sky as one
/// project, nearest first, without that project.
pub(crate) fn candidates<S: StackCatalogs>(
    state: &S,
    catalog: &DatabaseId,
    project: ProjectId,
) -> Result<Vec<Candidate>, AppError> {
    let of = state.catalog(catalog).ok_or(AppError::NotFound)?;
    let own = of
        .catalog()
        .read_blocking(listed)?
        .remove(&project)
        .ok_or(AppError::NotFound)?;
    let same = |left: &Option<String>, right: &Option<String>| match (left, right) {
        (Some(left), Some(right)) => left.eq_ignore_ascii_case(right),
        _ => false,
    };
    let own_frames = of
        .catalog()
        .read_blocking(|conn| frame_guids(conn, project))?;
    let mut found = Vec::new();
    for other in state.all_databases() {
        let id = &other.catalog().id;
        let projects = match other.catalog().read_blocking(listed) {
            Ok(projects) => projects,
            Err(error) => {
                // One catalog that is away hides only its own projects.
                tracing::warn!(db = %id, "Could not look for projects to fuse: {}", error.message());
                continue;
            }
        };
        for (project_id, listed) in projects {
            if (id == catalog && project_id == project) || listed.frames == 0 {
                continue;
            }
            let same_project = same(&own.guid, &listed.guid);
            let same_target = own
                .targets
                .iter()
                .any(|(guid, _)| listed.targets.iter().any(|(other, _)| same(guid, other)));
            let apart_degrees = own
                .targets
                .iter()
                .filter_map(|(_, position)| *position)
                .flat_map(|from| {
                    listed
                        .targets
                        .iter()
                        .filter_map(move |(_, to)| to.map(|to| separation(from, to)))
                })
                .min_by(f64::total_cmp);
            if !same_project
                && !same_target
                && apart_degrees.is_none_or(|apart| apart > NEAR_DEGREES)
            {
                continue;
            }
            let shared_frames = other
                .catalog()
                .read_blocking(|conn| frame_guids(conn, project_id))?
                .intersection(&own_frames)
                .count();
            found.push(Candidate {
                catalog: id.clone(),
                catalog_name: other.catalog().name.clone(),
                project_id,
                project: listed.guid,
                project_name: listed.name,
                same_project,
                apart_degrees,
                frames: listed.frames,
                shared_frames,
            });
        }
    }
    found.sort_by(|left, right| {
        right
            .same_project
            .cmp(&left.same_project)
            .then_with(|| {
                left.apart_degrees
                    .unwrap_or(f64::MAX)
                    .total_cmp(&right.apart_degrees.unwrap_or(f64::MAX))
            })
            .then_with(|| left.catalog_name.cmp(&right.catalog_name))
    });
    Ok(found)
}

/// Every project of a catalog. A target counts when it has frames, unless
/// none of the project's has.
fn listed(conn: &rusqlite::Connection) -> Result<BTreeMap<ProjectId, Listed>, AppError> {
    let guid = |table: &str| {
        if has_column(conn, table, "guid") {
            format!("{table}.guid")
        } else {
            "NULL".to_string()
        }
    };
    let query = format!(
        "SELECT project.Id, {}, project.name, target.Id, {}, target.ra, target.dec,
                (SELECT count(*) FROM acquiredimage WHERE targetId = target.Id)
         FROM project JOIN target ON target.projectid = project.Id",
        guid("project"),
        guid("target")
    );
    let named = |guid: Option<String>| guid.filter(|guid| !guid.trim().is_empty());
    let mut projects: BTreeMap<ProjectId, Listed> = BTreeMap::new();
    let mut statement = conn.prepare(&query).map_err(AppError::db)?;
    let mut rows = statement.query([]).map_err(AppError::db)?;
    while let Some(row) = rows.next().map_err(AppError::db)? {
        let read = || -> rusqlite::Result<_> {
            // Target Scheduler keeps right ascension in hours.
            let ra: Option<f64> = row.get(5)?;
            Ok((
                row.get::<_, ProjectId>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(4)?,
                ra.map(|hours| hours * 15.0).zip(row.get(6)?),
                row.get::<_, u32>(7)?,
            ))
        };
        let (id, guid, name, target, position, frames) = read().map_err(AppError::db)?;
        let project = projects.entry(id).or_insert_with(|| Listed {
            guid: named(guid),
            name: name.unwrap_or_default(),
            frames: 0,
            targets: Vec::new(),
        });
        if frames > 0 && project.frames == 0 {
            project.targets.clear();
        }
        if frames > 0 || project.frames == 0 {
            project.targets.push((named(target), position));
        }
        project.frames += frames;
    }
    Ok(projects)
}

/// The GUIDs of a project's frames. A sync copies a frame with its GUID.
pub(crate) fn frame_guids(
    conn: &rusqlite::Connection,
    project: ProjectId,
) -> Result<HashSet<String>, AppError> {
    if !has_column(conn, "acquiredimage", "guid") {
        return Ok(HashSet::new());
    }
    conn.prepare(
        "SELECT lower(guid) FROM acquiredimage
         WHERE trim(IFNULL(guid, '')) <> ''
           AND targetId IN (SELECT Id FROM target WHERE projectid = ?1)",
    )
    .and_then(|mut statement| statement.query_map([project], |row| row.get(0))?.collect())
    .map_err(AppError::db)
}

/// Refuses projects that hold copies of the same frames, which would count
/// twice in a fused stack.
pub(crate) fn refuse_copies(rigs: &[Rig]) -> Result<(), AppError> {
    let mut seen: Vec<(&Rig, HashSet<String>)> = Vec::new();
    for rig in rigs {
        let frames = rig
            .catalog
            .catalog()
            .read_blocking(|conn| frame_guids(conn, rig.project))?;
        for (other, theirs) in &seen {
            let shared = frames.intersection(theirs).count();
            if shared > 0 {
                return Err(AppError::BadRequest(format!(
                    "{} and {} both have {shared} of the same frames, which would count twice. \
                     Choose only one of them.",
                    other.member.catalog_name, rig.member.catalog_name
                )));
            }
        }
        seen.push((rig, frames));
    }
    Ok(())
}

/// The angle between two positions, in degrees.
fn separation(from: (f64, f64), to: (f64, f64)) -> f64 {
    let ((ra1, dec1), (ra2, dec2)) = (
        (from.0.to_radians(), from.1.to_radians()),
        (to.0.to_radians(), to.1.to_radians()),
    );
    let half = |angle: f64| (angle / 2.0).sin().powi(2);
    let chord = half(dec2 - dec1) + dec1.cos() * dec2.cos() * half(ra2 - ra1);
    (2.0 * chord.sqrt().min(1.0).asin()).to_degrees()
}

/// The rigs' targets that have frames, matched: those with the same GUID,
/// then those that point nearest to each other. Each target has its rig's
/// place in `rigs`. In a mosaic a target that matches none is a panel of its
/// own; otherwise it is left out, since there is nothing to fuse it with.
pub(crate) fn matched(rigs: &[Rig], mosaic: bool) -> Vec<Vec<(usize, RigTarget)>> {
    let mut groups: Vec<Vec<(usize, RigTarget)>> = Vec::new();
    for (at, rig) in rigs.iter().enumerate() {
        let mut left: Vec<RigTarget> = rig
            .targets
            .iter()
            .filter(|target| target.has_frames)
            .cloned()
            .collect();
        let free = |group: &[(usize, RigTarget)]| group.iter().all(|(rig, _)| *rig != at);
        left.retain(|target| {
            let same = groups.iter_mut().find(|group| {
                free(group)
                    && group
                        .iter()
                        .any(|(_, other)| other.guid.eq_ignore_ascii_case(&target.guid))
            });
            same.map(|group| group.push((at, target.clone()))).is_none()
        });
        loop {
            let nearest = left
                .iter()
                .enumerate()
                .flat_map(|(place, target)| {
                    groups
                        .iter()
                        .enumerate()
                        .filter(|(_, group)| free(group))
                        .filter_map(move |(group, members)| {
                            let from = target.position?;
                            let apart = members
                                .iter()
                                .filter_map(|(_, other)| other.position)
                                .map(|to| separation(from, to))
                                .min_by(f64::total_cmp)?;
                            (apart <= NEAR_DEGREES).then_some((apart, place, group))
                        })
                })
                .min_by(|left, right| left.0.total_cmp(&right.0));
            let Some((_, place, group)) = nearest else {
                break;
            };
            let target = left.remove(place);
            groups[group].push((at, target));
        }
        groups.extend(left.into_iter().map(|target| vec![(at, target)]));
    }
    if !mosaic {
        groups.retain(|group| group.len() > 1);
    }
    groups
}

/// A fused project of these rigs, with their targets [`matched`]. It is a
/// mosaic when `mosaic` says so or a rig's project is marked as one.
pub(crate) fn propose(rigs: &[Rig], mosaic: bool) -> FusedProjectDraft {
    let mosaic = mosaic || rigs.iter().any(|rig| rig.mosaic);
    FusedProjectDraft {
        name: rigs
            .first()
            .map(|rig| rig.member.project_name.clone())
            .unwrap_or_default(),
        cover: if mosaic {
            Cover::AllSky
        } else {
            Cover::OneFrame
        },
        mosaic,
        members: rigs.iter().map(|rig| rig.member.clone()).collect(),
        targets: matched(rigs, mosaic)
            .into_iter()
            .zip(1..)
            .map(|(group, number)| FusedTargetDraft {
                id: None,
                name: group[0].1.name.clone(),
                panel: mosaic.then_some(number),
                members: group
                    .into_iter()
                    .map(|(at, target)| TargetMember {
                        catalog: rigs[at].member.catalog.clone(),
                        target: target.guid,
                    })
                    .collect(),
            })
            .collect(),
    }
}
