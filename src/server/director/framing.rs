//! Framing geometry and drafts for the planning view. The shared core does
//! the arithmetic; the browser draws it. A draft is editable intent, not an
//! allocation, and the preview is stateless.

use super::*;
use crate::server::director::Host;
use psf_guard_director_core::{
    bandpass::{default_exposure_seconds, BandpassKind, ExposureContext},
    framing::{
        coverage_issues, FramingPreview, FramingRequest, LayoutIssue, LayoutIssueKind, PanelSize,
    },
    optics::FieldOfView,
};

/// A layout issue in a few words, for warnings and refusals.
pub(super) fn describe_issue(issue: &LayoutIssue) -> String {
    let percent = issue
        .percent
        .map(|value| format!("{value:.0}%"))
        .unwrap_or_default();
    let pair = issue.panels.join(" and ");
    match issue.kind {
        LayoutIssueKind::ThinOverlap => format!("{pair} overlap by only {percent}"),
        LayoutIssueKind::Gap => format!("{pair} leave a gap of {percent} of a panel"),
        LayoutIssueKind::Isolated => format!("{pair} overlaps no other panel by the minimum"),
        LayoutIssueKind::Disconnected => format!(
            "the panels fall into {} groups that do not overlap, starting at {}",
            issue.panels.len(),
            issue.panels.join(", ")
        ),
    }
}

/// A rig that shoots a plan, as its framing's warnings need it.
pub(super) struct ShootingRig {
    pub id: Uuid,
    pub name: String,
    /// Its camera's field, standing in for a size its own framing leaves unset.
    pub field: Option<PanelSize>,
}

/// A rig's field from its profile's optics, when they give one.
pub(super) fn rig_field(profile: Option<&RigProfile>) -> Option<PanelSize> {
    profile
        .and_then(|p| p.optics.as_ref())
        .and_then(|optics| optics.value.field_of_view().ok())
        .map(|fov| PanelSize {
            width_degrees: fov.width_degrees,
            height_degrees: fov.height_degrees,
        })
}

/// What a plan's framings leave short as one cover of the object, one line
/// each: the shared framing while a rig in `shooting` shoots it, and each of
/// those rigs' own framings. A thin overlap is said where two panels of one
/// framing meet; a gap, a lone panel and groups apart are read across every
/// framing, so a rig's own panels may sit apart where another framing fills
/// the sky. A rig's panels carry its name. A separate framing the core
/// cannot lay out is left to that rig's own warning.
pub(super) fn cover_warnings(framing: &FramingDraft, shooting: &[ShootingRig]) -> Vec<String> {
    let mut cover: Vec<(Option<&str>, FramingRequest)> = Vec::new();
    if shooting
        .iter()
        .any(|rig| framing.rig_framing(rig.id).is_none())
        && let Some(request) = framing.shared_request()
    {
        cover.push((None, request));
    }
    for own in &framing.rig_framings {
        let Some(rig) = shooting.iter().find(|rig| rig.id == own.rig_id) else {
            continue;
        };
        if let Some(layout) = framing.layout_for(own.rig_id, rig.field)
            && layout.request().validate().is_ok()
        {
            cover.push((Some(rig.name.as_str()), layout.request()));
        }
    }
    let label = |framing: usize, id: &str| match cover[framing].0 {
        Some(name) if !name.is_empty() => format!("{name} {id}"),
        _ => id.to_owned(),
    };
    let requests: Vec<FramingRequest> = cover.iter().map(|(_, request)| request.clone()).collect();
    let issues: Vec<LayoutIssue> = match coverage_issues(&requests) {
        Ok(issues) => issues
            .into_iter()
            .map(|issue| LayoutIssue {
                kind: issue.kind,
                panels: issue
                    .panels
                    .iter()
                    .map(|panel| label(panel.framing, &panel.id))
                    .collect(),
                percent: issue.percent,
            })
            .collect(),
        // Framings too far apart to share a plane are read one by one.
        Err(_) => requests
            .iter()
            .enumerate()
            .flat_map(|(f, request)| {
                request
                    .issues()
                    .unwrap_or_default()
                    .into_iter()
                    .map(move |issue| (f, issue))
            })
            .map(|(f, issue)| LayoutIssue {
                panels: issue.panels.iter().map(|id| label(f, id)).collect(),
                ..issue
            })
            .collect(),
    };
    issues
        .iter()
        .map(|issue| format!("Panels: {}.", describe_issue(issue)))
        .collect()
}

use crate::server::database_context::DatabaseContext;
use psf_guard_director_core::framing::{MeasuredGeometry, MeasuredSource, PanelPlacement};
use psf_guard_director_meta::{framing::FramingDraft, profile::RigProfile, site_profile::RigSite};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) async fn preview<S: Host>(
    State(state): State<Arc<S>>,
    Json(request): Json<FramingRequest>,
) -> Result<Json<ApiResponse<FramingPreview>>, Error> {
    enabled(&state)?;
    let preview = request.preview().map_err(|_| Error::Invalid)?;
    Ok(Json(ApiResponse::success(preview)))
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorFramingDraftView")]
pub(super) struct DraftView {
    project: NamedIdentity,
    draft: Option<FramingDraft>,
}

pub(super) async fn get_draft<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<DraftView>>, Error> {
    let view = enabled(&state)?
        .query(move |store| {
            let project = store.project(id)?.ok_or(StoreError::NotFound)?;
            let draft = store.framing_draft(id)?;
            Ok(DraftView { project, draft })
        })
        .await?;
    Ok(Json(ApiResponse::success(view)))
}

/// The body is the whole draft; its `revision` is the one the caller read.
pub(super) async fn put_draft<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
    Json(mut draft): Json<FramingDraft>,
) -> Result<Json<ApiResponse<DraftView>>, Error> {
    if draft.project_id != id {
        return Err(Error::Invalid);
    }
    draft.updated_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let service = enabled(&state)?;
    let catalogs: Vec<Arc<DatabaseContext>> = state
        .databases()
        .read()
        .map_err(|_| Error::Internal)?
        .values()
        .cloned()
        .collect();
    let instance_id = service.instance_id;
    // Only the server reads frames, so the shot geometry a locked panel is
    // drawn from is the server's own reading, written here whatever the
    // body carries: a client never has to echo it, and a reading that moved
    // on since the editor last asked cannot make a save fail. A panel no
    // frame speaks for now keeps the reading it had; an unlocked panel is
    // planned and has none.
    let draft = if draft.layout.has_locked()
        || draft.rig_framings.iter().any(|own| own.layout.has_locked())
    {
        service
            .clone()
            .with_reader(move |store| {
                let stored = store.framing_draft(id)?;
                let mut keying = draft.clone();
                for_each_panel(&mut keying, |rig, panel| {
                    panel.measured = stored
                        .as_ref()
                        .and_then(|stored| measured_in(stored, rig, &panel.id));
                });
                let mosaic =
                    super::mosaic::collect_for(store, id, &catalogs, instance_id, Some(&keying))?;
                let mut draft = draft;
                for_each_panel(&mut draft, |rig, panel| {
                    panel.measured = if panel.locked {
                        mosaic
                            .measured()
                            .iter()
                            .find(|m| m.framing_rig_id == rig && m.panel_id == panel.id)
                            .map(|m| m.geometry.clone())
                            .or_else(|| {
                                stored
                                    .as_ref()
                                    .and_then(|stored| measured_in(stored, rig, &panel.id))
                            })
                    } else {
                        None
                    };
                });
                Ok::<_, Error>(draft)
            })
            .await?
    } else {
        let mut draft = draft;
        for_each_panel(&mut draft, |_, panel| panel.measured = None);
        draft
    };
    // A locked panel is not also unlocked by hand, and only a locked panel
    // measured from its frames plans at the angle they were shot at.
    let mut draft = draft;
    for_each_panel(&mut draft, |_, panel| {
        if panel.locked {
            panel.unlocked_by_hand = false;
        }
        if !panel.locked
            || panel
                .measured
                .as_ref()
                .is_none_or(|measured| measured.source == MeasuredSource::Plan)
        {
            panel.plan_at_shot_angle = false;
        }
    });
    let view = service
        .with_writer(move |store| -> Result<DraftView, Error> {
            let project = store.project(id)?.ok_or(StoreError::NotFound)?;
            let expected = draft.revision;
            // Said here with the panels' names; the store refuses it too.
            if let Some(stored) = store.framing_draft(id)?
                && stored.revision == expected
            {
                let moved = stored.locked_moves(&draft);
                if !moved.is_empty() {
                    return Err(Error::Refused(locked_refusal(store, &moved)?));
                }
            }
            let saved = store.save_framing_draft(&draft, expected)?;
            Ok(DraftView {
                project,
                draft: Some(saved),
            })
        })
        .await?;
    Ok(Json(ApiResponse::success(view)))
}

/// Every panel of a draft's framings, with the rig framed on its own it
/// belongs to (`None` for the shared framing).
fn for_each_panel(
    draft: &mut FramingDraft,
    mut visit: impl FnMut(Option<Uuid>, &mut PanelPlacement),
) {
    for panel in &mut draft.layout.panels {
        visit(None, panel);
    }
    for own in &mut draft.rig_framings {
        let rig = own.rig_id;
        for panel in &mut own.layout.panels {
            visit(Some(rig), panel);
        }
    }
}

/// A panel's stored shot geometry, in the shared framing or a rig's own.
fn measured_in(draft: &FramingDraft, rig: Option<Uuid>, id: &str) -> Option<MeasuredGeometry> {
    let layout = match rig {
        Some(rig) => &draft.rig_framing(rig)?.layout,
        None => &draft.layout,
    };
    layout.panel(id)?.measured.clone()
}

/// Why a save that would move locked panels is refused, in words: each
/// panel by id, a rig's own by the rig's name, and what holds them.
fn locked_refusal(store: &MetaStore, moved: &[String]) -> Result<String, Error> {
    let mut shared = Vec::new();
    let mut own: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in moved {
        match entry
            .split_once(':')
            .and_then(|(rig, id)| Uuid::parse_str(rig).ok().map(|rig| (rig, id)))
        {
            Some((rig, id)) => {
                let name = store
                    .rig(rig)?
                    .map_or_else(|| "a rig".to_owned(), |rig| rig.name);
                own.entry(name).or_default().push(id.to_owned());
            }
            None => shared.push(entry.clone()),
        }
    }
    let list = |ids: &[String]| {
        format!(
            "panel{} {}",
            if ids.len() == 1 { "" } else { "s" },
            ids.join(", ")
        )
    };
    let mut parts = Vec::new();
    if !shared.is_empty() {
        parts.push(list(&shared));
    }
    for (name, ids) in &own {
        parts.push(format!("{} of {name}'s own framing", list(ids)));
    }
    Ok(format!(
        "Locked {} would move: a locked panel keeps its place, angle and size, even when the shared center or angle changes. Unlock {} first.",
        parts.join(" and "),
        if moved.len() == 1 { "it" } else { "them" },
    ))
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorRigProfileSummary")]
pub(super) struct RigProfileSummary {
    rig: NamedIdentity,
    catalog_slug: String,
    catalog_name: String,
    profile: Option<RigProfile>,
    field_of_view: Option<FieldOfView>,
    /// Starting exposure lengths for this rig's optics and sky, per band kind.
    default_exposure_seconds: DefaultExposures,
    /// The location and horizon planning uses: the rig's own, else its site's.
    site: RigSite,
    /// The rig's filters: its Director plugin's wheel, else the list typed
    /// in Rig setup. `None` when neither is known.
    filter_list: Option<psf_guard_director_meta::profile::RigFilters>,
}

#[derive(Serialize, ts_rs::TS)]
pub(super) struct DefaultExposures {
    broadband: f64,
    narrowband: f64,
}

fn default_exposures(
    profile: Option<&RigProfile>,
    field_of_view: Option<&FieldOfView>,
) -> DefaultExposures {
    let context = |kind| ExposureContext {
        focal_ratio: field_of_view.and_then(|fov| fov.focal_ratio),
        bortle_class: profile
            .and_then(|p| p.sky_quality.as_ref())
            .map(|sky| sky.value.bortle_class),
        kind,
    };
    DefaultExposures {
        broadband: default_exposure_seconds(context(BandpassKind::Broadband)),
        narrowband: default_exposure_seconds(context(BandpassKind::Narrowband)),
    }
}

/// Every registered database that is bound to a rig, with the rig's profile.
/// Databases that cannot be opened or are not bound are left out, not failed.
pub(super) async fn rig_profiles<S: Host>(
    State(state): State<Arc<S>>,
) -> Result<Json<ApiResponse<Vec<RigProfileSummary>>>, Error> {
    let service = enabled(&state)?;
    let catalogs: Vec<_> = state
        .databases()
        .read()
        .map_err(|_| Error::Internal)?
        .values()
        .cloned()
        .collect();
    let summaries = service
        .clone()
        .with_reader(move |store| {
            let mut summaries = Vec::new();
            for (identity, catalog) in identified_catalogs(&catalogs, service.instance_id).iter() {
                let Some(binding) = store.catalog_rig(identity.id)? else {
                    continue;
                };
                let profile = store.rig_profile(binding.rig.id)?;
                let site = store.rig_site(binding.rig.id, profile.as_ref())?;
                let field_of_view = profile
                    .as_ref()
                    .and_then(|p| p.optics.as_ref())
                    .and_then(|optics| optics.value.field_of_view().ok());
                summaries.push(RigProfileSummary {
                    rig: binding.rig,
                    catalog_slug: catalog.id.clone(),
                    catalog_name: catalog.name.clone(),
                    default_exposure_seconds: default_exposures(
                        profile.as_ref(),
                        field_of_view.as_ref(),
                    ),
                    filter_list: profile.as_ref().and_then(RigProfile::known_filters),
                    profile,
                    field_of_view,
                    site,
                });
            }
            summaries.sort_by(|a, b| a.catalog_name.cmp(&b.catalog_name));
            Ok::<_, Error>(summaries)
        })
        .await?;
    Ok(Json(ApiResponse::success(summaries)))
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`crate::server::api_types`).
#[cfg(test)]
pub(in crate::server) const API_TYPES: &[crate::server::api_types::Declaration] = {
    use crate::server::api_types::declaration;
    &[
        declaration::<DraftView>(),
        declaration::<RigProfileSummary>(),
        declaration::<DefaultExposures>(),
    ]
};
