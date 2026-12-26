//! The mosaic preview: each panel's finished stacks, placed by their plate
//! solves over the plan's geometry. A review aid for coverage and seams,
//! never a processed image; panels from different rigs stay apart. The
//! panels are the targets an activation wrote, or for a rig no activation
//! reached, the targets of its linked Target Scheduler project: a plan taken
//! in from Target Scheduler that already matches it is never activated.

use super::*;
use crate::Host;
use psf_guard_core::sky_preview::SkyPreview;
use psf_guard_director_core::framing::{MeasuredGeometry, MeasuredSource, PanelSize};
use psf_guard_director_meta::framing::FramingDraft;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::{ProjectId, StackTarget, TargetId};
use rusqlite::OptionalExtension;
use std::collections::BTreeMap;

#[derive(Serialize, ts_rs::TS)]
struct PanelProgress {
    desired: i64,
    acquired: i64,
    accepted: i64,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMosaicPanel")]
struct MosaicPanel {
    panel_id: String,
    rig: NamedIdentity,
    catalog_slug: Option<DatabaseId>,
    catalog_name: String,
    /// The target's GUID; a row made by hand in an old schema may have none.
    target_guid: Option<Uuid>,
    /// The target's row and name in the rig database, when it still exists.
    target_id: Option<TargetId>,
    target_name: Option<String>,
    /// Frames the panel's exposure plans ask for, have, and have accepted.
    progress: Option<PanelProgress>,
    /// `ready`: a stack preview placed by its plate solve. `unsolved`: a stack
    /// exists but no solve reaches its grid, so it cannot be placed.
    /// `no_stack`, `missing_target`, `missing_catalog`: nothing to draw yet.
    #[ts(type = "'ready' | 'unsolved' | 'no_stack' | 'missing_target' | 'missing_catalog'")]
    status: &'static str,
    /// The stack drawn by default: the first of `stacks`.
    preview: Option<SkyPreview>,
    /// Every finished stack of the panel's target, best first.
    stacks: Vec<SkyPreview>,
}

/// Where a framing panel's frames were shot, for the framing to draw it
/// as shot ([`super::measured`]).
#[derive(Clone, Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMeasuredPanel")]
pub struct MeasuredPanel {
    /// The rig framed on its own the panel belongs to; `None` for the
    /// shared framing.
    pub framing_rig_id: Option<Uuid>,
    pub panel_id: String,
    pub geometry: MeasuredGeometry,
    /// The angle the panel's target is planned at in the rig database:
    /// the angle Sequence grades its frames against. `None` when the
    /// database records none.
    pub target_angle_degrees: Option<f64>,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMosaicPreview")]
pub struct Mosaic {
    project: NamedIdentity,
    /// `None` until the project has been activated; panels then come from
    /// the linked Target Scheduler projects alone.
    activation_revision: Option<u64>,
    framing_revision: Option<u64>,
    /// The saved framing moved on since the activation. Solved stacks still
    /// sit where their solves put them; the plan's panels may have moved.
    framing_stale: bool,
    panels: Vec<MosaicPanel>,
    /// The stacks fused from those of the plan's rigs.
    fused: Vec<crate::host::FusedStacks>,
    /// Each framing panel with frames, where they were shot. A panel more
    /// than one rig shot is measured from the rig with the best evidence.
    measured: Vec<MeasuredPanel>,
    warnings: Vec<String>,
}

fn target_row(
    connection: &rusqlite::Connection,
    guid: Uuid,
) -> rusqlite::Result<Option<(TargetId, String)>> {
    connection
        .query_row(
            "SELECT Id, name FROM target WHERE guid = ?1",
            [guid.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

/// A panel's progress over the plans the activation gave it that are still
/// on: not the target's other plans, ones turned off, or twins.
fn progress(
    connection: &rusqlite::Connection,
    target_id: TargetId,
    plans: &[String],
) -> rusqlite::Result<PanelProgress> {
    let mut total = PanelProgress {
        desired: 0,
        acquired: 0,
        accepted: 0,
    };
    for guid in plans {
        let row: Option<(i64, i64, i64)> = connection
            .query_row(
                "SELECT IFNULL(desired, 0), IFNULL(acquired, 0), IFNULL(accepted, 0)
                 FROM exposureplan WHERE guid = ?1 AND targetid = ?2 AND COALESCE(enabled, 1) = 1",
                rusqlite::params![guid, target_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((desired, acquired, accepted)) = row {
            total.desired += desired;
            total.acquired += acquired;
            total.accepted += accepted;
        }
    }
    Ok(total)
}

/// The panel each target of a linked project stands for, named the way the
/// framing taken in from it names its panels: a lone target is the single
/// panel `r1c1`, and targets on a grid are its cells. Targets that form no
/// grid keep their names. So the framing view knows which of its panels
/// already have frames before any activation.
pub fn linked_panel_ids(
    connection: &rusqlite::Connection,
    project: Uuid,
    targets: &[(TargetId, String, Option<Uuid>)],
) -> Result<Vec<String>, Error> {
    if targets.len() == 1 {
        return Ok(vec!["r1c1".into()]);
    }
    let row: Option<ProjectId> = connection
        .query_row(
            "SELECT Id FROM project WHERE lower(guid) = lower(?1)",
            [project.to_string()],
            |row| row.get(0),
        )
        .optional()
        .map_err(StoreError::from)?;
    let cells = match row {
        Some(row) => psf_guard_mosaic::grid::inferred_mosaic(connection, row)
            .map_err(StoreError::from)?
            .unwrap_or_default(),
        None => vec![],
    };
    Ok(targets
        .iter()
        .map(|(target_id, name, _)| {
            cells
                .iter()
                .find(|cell| cell.target_id == *target_id)
                .map_or_else(
                    || name.clone(),
                    |cell| format!("r{}c{}", cell.row, cell.column),
                )
        })
        .collect())
}

/// A linked project's targets: row, name and GUID.
pub fn project_targets(
    connection: &rusqlite::Connection,
    project: Uuid,
) -> rusqlite::Result<Vec<(TargetId, String, Option<Uuid>)>> {
    let mut statement = connection.prepare(
        "SELECT t.Id, IFNULL(t.name, ''), t.guid FROM target t JOIN project p ON p.Id = t.projectid
         WHERE lower(p.guid) = lower(?1) ORDER BY t.Id",
    )?;
    let rows = statement.query_map([project.to_string()], |row| {
        Ok((
            row.get::<_, TargetId>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?
                .and_then(|guid| Uuid::parse_str(guid.trim()).ok()),
        ))
    })?;
    rows.collect()
}

/// A target's progress over every exposure plan of it that is on.
fn target_progress(
    connection: &rusqlite::Connection,
    target_id: TargetId,
) -> rusqlite::Result<PanelProgress> {
    connection.query_row(
        "SELECT IFNULL(SUM(desired), 0), IFNULL(SUM(acquired), 0), IFNULL(SUM(accepted), 0)
         FROM exposureplan WHERE targetid = ?1 AND COALESCE(enabled, 1) = 1",
        [target_id],
        |row| {
            Ok(PanelProgress {
                desired: row.get(0)?,
                acquired: row.get(1)?,
                accepted: row.get(2)?,
            })
        },
    )
}

/// Where a panel's default stack stands.
fn status_of(target_id: Option<TargetId>, preview: Option<&SkyPreview>) -> &'static str {
    match (target_id, preview) {
        (None, _) => "missing_target",
        (Some(_), None) => "no_stack",
        (Some(_), Some(preview)) if preview.wcs.is_some() => "ready",
        (Some(_), Some(_)) => "unsolved",
    }
}

/// How much a measurement proves, for choosing among rigs.
fn rank(geometry: &MeasuredGeometry) -> (u8, u32) {
    let source = match geometry.source {
        MeasuredSource::Solved => 2,
        MeasuredSource::Header => 1,
        MeasuredSource::Plan => 0,
    };
    (source, geometry.frames)
}

/// The field a panel's measurement falls back on when no solve or header
/// gives one: the size it was measured with before, so a new camera does
/// not resize it; else the size the framing plans with.
fn fallback_size(
    draft: &FramingDraft,
    framing_rig_id: Option<Uuid>,
    panel_id: &str,
) -> Option<PanelSize> {
    let (layout, panel) = match framing_rig_id.and_then(|rig| draft.rig_framing(rig)) {
        Some(own) => (&own.layout, own.panel.or(draft.panel)),
        None => (&draft.layout, draft.panel),
    };
    layout
        .panel(panel_id)
        .and_then(|placement| placement.measured.as_ref())
        .map(|measured| measured.size)
        .or(panel)
}

/// The mosaic of project `id` as the rig databases hold it: its panels'
/// targets, progress and stacks, and where each panel's frames were shot.
pub fn collect(
    store: &MetaStore,
    id: Uuid,
    catalogs: &[Arc<dyn Catalog>],
    instance_id: Uuid,
) -> Result<Mosaic, Error> {
    collect_for(store, id, catalogs, instance_id, None)
}

/// [`collect`], with shot geometry keyed by `keying` (the framings a save
/// is about to store) instead of the stored draft: which rigs are framed on
/// their own, and the sizes a panel falls back on.
pub fn collect_for(
    store: &MetaStore,
    id: Uuid,
    catalogs: &[Arc<dyn Catalog>],
    instance_id: Uuid,
    keying: Option<&FramingDraft>,
) -> Result<Mosaic, Error> {
    let project = store.project(id)?.ok_or(Error::Missing)?;
    let stored = store.framing_draft(id)?;
    let framing_revision = stored.as_ref().map(|draft| draft.revision);
    // Only a change activation writes moves the rectangles off the stacks.
    let layout_revision = stored.as_ref().map(|draft| draft.layout_revision);
    let framing = keying.or(stored.as_ref());
    let activation = store.activation(id)?;
    let framing_stale = activation.as_ref().is_some_and(|activation| {
        layout_revision.is_some_and(|revision| revision > activation.framing_revision)
    });
    // One stack index read per rig database, however many panels it owns.
    let mut stacks: BTreeMap<DatabaseId, std::collections::HashMap<StackTarget, Vec<SkyPreview>>> =
        BTreeMap::new();
    let mut panels = Vec::new();
    let mut warnings = Vec::new();
    // The best measurement so far of each framing panel.
    let mut measured: BTreeMap<(Option<Uuid>, String), (MeasuredGeometry, Option<f64>)> =
        BTreeMap::new();
    let found = identified_catalogs(catalogs, instance_id);
    warnings.extend(found.duplicates.iter().cloned());
    // Measuring reads frame headers, so it runs with no reader held; it
    // reads the catalog in steps of its own.
    let mut measure = |rig: Uuid, context: &dyn Catalog, panel_id: &str, target_id: TargetId| {
        let Some(draft) = framing else {
            return Ok::<_, Error>(());
        };
        let key = (draft.rig_framing(rig).map(|_| rig), panel_id.to_owned());
        let size = fallback_size(draft, key.0, panel_id);
        let geometry =
            super::measured::measure_target(context, target_id, size).map_err(|error| {
                tracing::error!("measuring mosaic panel {panel_id}: {error:#}");
                Error::Internal
            })?;
        if let Some(geometry) = geometry
            && measured
                .get(&key)
                .is_none_or(|(best, _)| rank(&geometry) > rank(best))
        {
            let planned = context.catalog().read_blocking(|connection| {
                Ok::<_, Error>(
                    super::measured::planned_angle(connection, target_id)
                        .map_err(StoreError::from)?,
                )
            })?;
            measured.insert(key, (geometry, planned));
        }
        Ok(())
    };
    let mut panel = |rig: &NamedIdentity,
                     context: &dyn Catalog,
                     panel_id: String,
                     target_guid: Option<Uuid>,
                     row: Option<(TargetId, String)>,
                     progress: Option<PanelProgress>| {
        let found = stacks
            .entry(context.catalog().id.clone())
            .or_insert_with(|| context.sky_stacks());
        let (target_id, target_name) = match row {
            Some((target_id, name)) => (Some(target_id), Some(name)),
            None => (None, None),
        };
        let list = target_id
            .and_then(|target| found.get(&StackTarget::from(target)).cloned())
            .unwrap_or_default();
        let preview = list.first().cloned();
        MosaicPanel {
            panel_id,
            rig: rig.clone(),
            catalog_slug: Some(context.catalog().id.clone()),
            catalog_name: context.catalog().name.clone(),
            target_guid,
            target_id,
            target_name,
            progress,
            status: status_of(target_id, preview.as_ref()),
            preview,
            stacks: list,
        }
    };
    let mut reached = std::collections::BTreeSet::new();
    for activated in activation.iter().flat_map(|a| a.rigs.iter()) {
        reached.insert(activated.rig_id);
        let rig = store.rig(activated.rig_id)?.ok_or(Error::Missing)?;
        let Some(context) = found.get(activated.catalog_id) else {
            warnings.push(format!(
                "{}: its database is no longer registered on this server.",
                rig.name
            ));
            for target in &activated.targets {
                panels.push(MosaicPanel {
                    panel_id: target.panel_id.clone(),
                    rig: rig.clone(),
                    catalog_slug: None,
                    catalog_name: String::new(),
                    target_guid: Some(target.target_guid),
                    target_id: None,
                    target_name: None,
                    progress: None,
                    status: "missing_catalog",
                    preview: None,
                    stacks: vec![],
                });
            }
            continue;
        };
        for target in &activated.targets {
            // A plan summing several objectives is listed once.
            let plans: Vec<String> = activated
                .plans
                .iter()
                .filter(|plan| plan.target_guid == target.target_guid)
                .map(|plan| plan.exposureplan_guid.to_string())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            let (row, progress) = context.catalog().read_blocking(|connection| {
                let row = target_row(connection, target.target_guid).map_err(StoreError::from)?;
                let progress = row
                    .as_ref()
                    .map(|(target_id, _)| progress(connection, *target_id, &plans))
                    .transpose()
                    .map_err(StoreError::from)?;
                Ok::<_, Error>((row, progress))
            })?;
            if let Some((target_id, _)) = &row {
                measure(rig.id, context, &target.panel_id, *target_id)?;
            }
            panels.push(panel(
                &rig,
                context,
                target.panel_id.clone(),
                Some(target.target_guid),
                row,
                progress,
            ));
        }
    }
    // A rig no activation reached shows its linked project's targets.
    for (identity, context) in found.iter() {
        let Some(binding) = store.catalog_rig(identity.id)? else {
            continue;
        };
        if reached.contains(&binding.rig.id) {
            continue;
        }
        let linked = projects_of(store, identity.id, id)?;
        if linked.is_empty() {
            continue;
        }
        for source in linked {
            let listed = context.catalog().read_blocking(|connection| {
                let targets = project_targets(connection, source).map_err(StoreError::from)?;
                let ids = linked_panel_ids(connection, source, &targets)?;
                targets
                    .into_iter()
                    .zip(ids)
                    .map(|(target, panel_id)| {
                        let progress =
                            target_progress(connection, target.0).map_err(StoreError::from)?;
                        Ok((target, panel_id, progress))
                    })
                    .collect::<Result<Vec<_>, Error>>()
            })?;
            for ((target_id, name, guid), panel_id, progress) in listed {
                measure(binding.rig.id, context, &panel_id, target_id)?;
                panels.push(panel(
                    &binding.rig,
                    context,
                    panel_id,
                    guid,
                    Some((target_id, name)),
                    Some(progress),
                ));
            }
        }
    }
    if panels.is_empty() && activation.is_none() {
        warnings.push(
            "Link a Target Scheduler project or activate the plan; stacks appear once the rigs have shot their panels."
                .into(),
        );
    }
    panels.sort_by(|a, b| {
        a.panel_id
            .cmp(&b.panel_id)
            .then_with(|| a.rig.name.cmp(&b.rig.name))
    });
    Ok(Mosaic {
        project,
        activation_revision: activation.as_ref().map(|a| a.revision),
        framing_revision,
        framing_stale,
        panels,
        fused: vec![],
        measured: measured
            .into_iter()
            .map(
                |((framing_rig_id, panel_id), (geometry, target_angle_degrees))| MeasuredPanel {
                    framing_rig_id,
                    panel_id,
                    geometry,
                    target_angle_degrees,
                },
            )
            .collect(),
        warnings,
    })
}

/// The projects linked to plan `id`, each by its database and its GUID.
fn linked_projects(
    store: &MetaStore,
    id: Uuid,
    catalogs: &[Arc<dyn Catalog>],
    instance_id: Uuid,
) -> Result<Vec<(DatabaseId, Uuid)>, Error> {
    let mut linked = Vec::new();
    for (identity, context) in identified_catalogs(catalogs, instance_id).iter() {
        // One that Director has not taken in yet has no links.
        if store.catalog_rig(identity.id)?.is_none() {
            continue;
        }
        linked.extend(
            projects_of(store, identity.id, id)?
                .into_iter()
                .map(|project| (context.catalog().id.clone(), project)),
        );
    }
    Ok(linked)
}

/// The GUIDs of the projects in database `catalog` that plan `id` is linked
/// to.
fn projects_of(store: &MetaStore, catalog: Uuid, id: Uuid) -> Result<Vec<Uuid>, Error> {
    let mut after = None;
    let mut linked = Vec::new();
    loop {
        let page = store.catalog_project_mappings(catalog, after, 256)?;
        linked.extend(
            page.items
                .iter()
                .filter(|mapping| mapping.project_id == id)
                .map(|mapping| mapping.source_project_guid),
        );
        match page.next_after {
            Some(next) => after = Some(next),
            None => return Ok(linked),
        }
    }
}

impl Mosaic {
    pub fn measured(&self) -> &[MeasuredPanel] {
        &self.measured
    }
}

pub async fn get<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<Mosaic>>, Error> {
    let service = enabled(&state)?;
    let catalogs: Vec<Arc<dyn Catalog>> = state.all_databases();
    let instance_id = service.instance_id;
    let (mut mosaic, linked) = service
        .clone()
        .with_reader(move |store| {
            Ok::<_, Error>((
                collect(store, id, &catalogs, instance_id)?,
                linked_projects(store, id, &catalogs, instance_id)?,
            ))
        })
        .await?;
    // Reads the stack files' headers, with no reader held.
    mosaic.fused = tokio::task::spawn_blocking(move || state.fused_stacks(&linked))
        .await
        .map_err(|error| {
            tracing::error!("listing the fused stacks: {error}");
            Error::Internal
        })?;
    Ok(Json(ApiResponse::success(mosaic)))
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Mosaic>(),
        declaration::<MeasuredPanel>(),
        declaration::<PanelProgress>(),
        declaration::<MosaicPanel>(),
        declaration::<crate::host::FusedStacks>(),
    ]
};
