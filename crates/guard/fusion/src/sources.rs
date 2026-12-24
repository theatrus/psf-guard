//! Which finished stacks of the member projects make each fused stack.

use crate::model::{FusedProject, FusedTarget, FusedTargetId, Member};
use psf_guard_api::error::AppError;
use psf_guard_stack_preview::catalog::StackCatalog;
use psf_guard_stack_preview::finished::{finished_stacks, FinishedStack};
use psf_guard_stack_preview::host::StackCatalogs;
use psf_stacking::fuse::Cover;
use psf_stacking::ids::{ProjectId, TargetId};
use psf_stacking::ts_schema::has_column;
use psf_studio_core::color::{classify_filter, StackColorRole};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// A member project as its catalog has it now.
#[derive(Clone)]
pub(crate) struct Rig {
    pub member: Member,
    pub catalog: Arc<dyn StackCatalog>,
    pub project: ProjectId,
    /// Whether the project is marked as a mosaic.
    pub mosaic: bool,
    /// The project's targets that have a GUID.
    pub targets: Vec<RigTarget>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RigTarget {
    pub id: TargetId,
    pub guid: String,
    pub name: String,
    /// Its position, in degrees.
    pub position: Option<(f64, f64)>,
    /// Whether any frame was taken of it.
    pub has_frames: bool,
}

/// Why a member project cannot be read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Missing {
    Catalog,
    Project,
    Unreadable(String),
}

impl Missing {
    /// The reason as a sentence.
    pub fn sentence(&self, member: &Member) -> String {
        match self {
            Self::Catalog => format!(
                "The database {} is not registered or could not be opened",
                member.catalog_name
            ),
            Self::Project => format!(
                "{} no longer has the project {}",
                member.catalog_name, member.project_name
            ),
            Self::Unreadable(error) => {
                format!("{} could not be read: {error}", member.catalog_name)
            }
        }
    }
}

/// Reads a member project from its catalog.
pub(crate) fn find<S: StackCatalogs>(state: &S, member: &Member) -> Result<Rig, Missing> {
    let catalog = state.catalog(&member.catalog).ok_or(Missing::Catalog)?;
    let found = catalog
        .catalog()
        .read_blocking(|conn| {
            let mosaic = if has_column(conn, "project", "isMosaic") {
                "IFNULL(isMosaic, 0)"
            } else {
                "0"
            };
            let project = conn
                .query_row(
                    &format!(
                        "SELECT Id, name, {mosaic} FROM project WHERE guid = ?1 COLLATE NOCASE"
                    ),
                    [&member.project],
                    |row| {
                        Ok((
                            row.get::<_, ProjectId>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)? != 0,
                        ))
                    },
                )
                .optional()
                .map_err(AppError::db)?;
            let Some((project, name, mosaic)) = project else {
                return Ok(None);
            };
            Ok::<_, AppError>(Some((project, name, mosaic, targets(conn, project)?)))
        })
        .map_err(|error| Missing::Unreadable(error.message()))?;
    let (project, project_name, mosaic, targets) = found.ok_or(Missing::Project)?;
    Ok(Rig {
        member: Member {
            catalog_name: catalog.catalog().name.clone(),
            project_name,
            ..member.clone()
        },
        catalog,
        project,
        mosaic,
        targets,
    })
}

/// A project's GUID. `None` when it has none, or when the catalog no longer
/// has the project.
pub(crate) fn project_guid(
    catalog: &dyn StackCatalog,
    project: ProjectId,
) -> Result<Option<String>, AppError> {
    catalog.catalog().read_blocking(|conn| {
        if !has_column(conn, "project", "guid") {
            return Ok(None);
        }
        let guid: Option<Option<String>> = conn
            .query_row("SELECT guid FROM project WHERE Id = ?1", [project], |row| {
                row.get(0)
            })
            .optional()
            .map_err(AppError::db)?;
        Ok(guid.flatten().filter(|guid| !guid.trim().is_empty()))
    })
}

/// The targets of a project that have a GUID, by name.
pub(crate) fn targets(
    conn: &rusqlite::Connection,
    project: ProjectId,
) -> Result<Vec<RigTarget>, AppError> {
    conn.prepare(
        "SELECT Id, guid, name, ra, dec,
                EXISTS(SELECT 1 FROM acquiredimage WHERE targetId = target.Id)
         FROM target WHERE projectid = ?1 AND trim(IFNULL(guid, '')) <> '' ORDER BY name",
    )
    .and_then(|mut statement| {
        statement
            .query_map([project], |row| {
                // Target Scheduler keeps right ascension in hours.
                let ra: Option<f64> = row.get(3)?;
                Ok(RigTarget {
                    id: row.get(0)?,
                    guid: row.get(1)?,
                    name: row.get(2)?,
                    position: ra.map(|hours| hours * 15.0).zip(row.get(4)?),
                    has_frames: row.get(5)?,
                })
            })?
            .collect()
    })
    .map_err(AppError::db)
}

/// The members of a fused project that can be read, and those that cannot.
#[derive(Default)]
pub(crate) struct Rigs {
    pub found: Vec<Rig>,
    pub missing: Vec<(Member, Missing)>,
}

impl Rigs {
    pub fn of<S: StackCatalogs>(state: &S, project: &FusedProject) -> Self {
        let mut rigs = Self::default();
        for member in &project.members {
            match find(state, member) {
                Ok(rig) => rigs.found.push(rig),
                Err(missing) => rigs.missing.push((member.clone(), missing)),
            }
        }
        rigs
    }

    /// Why nothing can be fused while a rig is missing: without its stacks a
    /// finished fused stack would lose what it has from them.
    pub fn halt(&self) -> Option<String> {
        let (member, _) = self.missing.first()?;
        Some(format!(
            "The fused stacks are kept until {} is back, or until you take it out of this \
             project.",
            member.catalog_name
        ))
    }
}

/// A finished stack that a fused stack is made from.
#[derive(Clone)]
pub(crate) struct Source {
    pub rig: Rig,
    pub stack: FinishedStack,
    /// The target it is of, on its rig. `None` for a whole mosaic.
    pub target: Option<RigTarget>,
    pub panel: Option<u32>,
    /// What sentences about the fusion call it: its rig, and what tells it
    /// from the rig's other stacks of the filter.
    pub label: String,
}

impl Source {
    /// What identifies the stack's pixels, whatever its catalog is called.
    pub fn key(&self) -> String {
        format!(
            "{}/{}/{}/{}/{}",
            self.rig.member.project.to_ascii_lowercase(),
            self.stack.job,
            self.stack.group,
            self.stack
                .telescope
                .map_or_else(|| "whole".to_string(), |at| at.to_string()),
            self.stack.revision
        )
    }
}

/// A filter of one target, or of a whole mosaic, and the stacks it has.
#[derive(Clone)]
pub(crate) struct Channel {
    pub target: Option<FusedTargetId>,
    pub filter: String,
    pub sources: Vec<Source>,
}

impl Channel {
    /// Identifies the stacks this channel is fused from and how, without
    /// the canvas.
    pub fn inputs(&self, cover: Cover) -> String {
        let mut keys: Vec<String> = self.sources.iter().map(Source::key).collect();
        keys.sort();
        let mut digest = Sha256::new();
        digest.update(psf_stacking::fuse::made_with().as_bytes());
        digest.update(format!("\0{cover:?}").as_bytes());
        for key in keys {
            digest.update(b"\0");
            digest.update(key.as_bytes());
        }
        digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// How the filters of different rigs are matched: a mono filter by the
/// channel its name is for, such as `Ha` and `H-alpha`, and any other by
/// its name. A color stack never matches a mono one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct FilterKey {
    order: usize,
    color: bool,
    name: String,
}

const ROLES: [StackColorRole; 7] = [
    StackColorRole::Luminance,
    StackColorRole::Red,
    StackColorRole::Green,
    StackColorRole::Blue,
    StackColorRole::Ha,
    StackColorRole::Oiii,
    StackColorRole::Sii,
];

fn filter_key(stack: &FinishedStack) -> FilterKey {
    let color = stack.channels > 1;
    let role = (!color).then(|| classify_filter(&stack.filter)).flatten();
    match role {
        Some(role) => FilterKey {
            order: ROLES.iter().position(|known| *known == role).unwrap_or(0),
            color,
            name: role.label().to_lowercase(),
        },
        None => FilterKey {
            order: ROLES.len(),
            color,
            name: stack.filter.trim().to_lowercase(),
        },
    }
}

/// What a filter is called on the fused project's page.
fn filter_name(stack: &FinishedStack) -> String {
    let name = stack.filter.trim();
    if stack.channels > 1 {
        return format!("{name} (color)");
    }
    classify_filter(name).map_or_else(|| name.to_string(), |role| role.label().to_string())
}

/// Every filter that the rigs have finished stacks of, by target.
pub(crate) fn channels(project: &FusedProject, rigs: &[Rig]) -> Result<Vec<Channel>, AppError> {
    let mut found: BTreeMap<(usize, FilterKey), Channel> = BTreeMap::new();
    let mut add = |place: usize, target: Option<&FusedTarget>, source: Source| {
        found
            .entry((place, filter_key(&source.stack)))
            .or_insert_with(|| Channel {
                target: target.map(|target| target.id),
                filter: filter_name(&source.stack),
                sources: Vec::new(),
            })
            .sources
            .push(source);
    };
    for rig in rigs {
        let stacks = finished_stacks(&*rig.catalog, rig.project)?;
        let whole = project.mosaic && covers_whole_project(project, rig);
        // A filter whose panels the rig stacked as one mosaic is taken from
        // that stack, which has the panels' frames already.
        let as_mosaic: HashSet<FilterKey> = stacks
            .iter()
            .filter(|stack| whole && stack.target.is_mosaic())
            .map(filter_key)
            .collect();
        for stack in stacks {
            let source = |target: Option<RigTarget>, panel, stack| Source {
                label: rig.member.catalog_name.clone(),
                rig: rig.clone(),
                stack,
                target,
                panel,
            };
            let in_mosaic = as_mosaic.contains(&filter_key(&stack));
            let Some(target_id) = stack.target.target() else {
                if in_mosaic {
                    add(0, None, source(None, None, stack));
                }
                continue;
            };
            if in_mosaic {
                continue;
            }
            let Some(own) = rig.targets.iter().find(|own| own.id == target_id) else {
                continue;
            };
            let Some((place, target)) = project.targets.iter().enumerate().find(|(_, target)| {
                target
                    .members
                    .iter()
                    .any(|member| is_target(member, rig, own))
            }) else {
                continue;
            };
            let source = source(Some(own.clone()), target.panel, stack);
            if project.mosaic {
                add(0, None, source);
            } else {
                add(place, Some(target), source);
            }
        }
    }
    let mut channels: Vec<Channel> = found.into_values().collect();
    for channel in &mut channels {
        label(&mut channel.sources);
    }
    Ok(channels)
}

fn is_target(member: &crate::model::TargetMember, rig: &Rig, target: &RigTarget) -> bool {
    member.catalog == rig.member.catalog && member.target.eq_ignore_ascii_case(&target.guid)
}

/// Whether every target the rig has frames of is part of the fused project,
/// so that its stack of the whole mosaic shows nothing else.
fn covers_whole_project(project: &FusedProject, rig: &Rig) -> bool {
    rig.targets
        .iter()
        .filter(|target| target.has_frames)
        .all(|own| {
            project.targets.iter().any(|target| {
                target
                    .members
                    .iter()
                    .any(|member| is_target(member, rig, own))
            })
        })
}

/// Labels a channel's sources by rig, adding the panel, the telescope or a
/// number where one rig has several.
fn label(sources: &mut [Source]) {
    let rigs: Vec<String> = sources.iter().map(|source| source.label.clone()).collect();
    let mut used = HashSet::new();
    for source in sources {
        if rigs.iter().filter(|rig| **rig == source.label).count() > 1 {
            let several_targets = source.panel.is_some() || source.target.is_none();
            let part = match (&source.target, &source.stack.telescope_label) {
                (Some(target), None) if several_targets => Some(target.name.clone()),
                (Some(target), Some(telescope)) if several_targets => {
                    Some(format!("{}, {telescope}", target.name))
                }
                (_, telescope) => telescope.clone(),
            };
            if let Some(part) = part {
                source.label = format!("{} · {part}", source.label);
            }
        }
        let plain = source.label.clone();
        let mut number = 2;
        while !used.insert(source.label.clone()) {
            source.label = format!("{plain} ({number})");
            number += 1;
        }
    }
}
