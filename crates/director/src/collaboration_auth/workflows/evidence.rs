//! Catalog-derived contribution evidence; the browser supplies identities only.
use super::*;
use crate::collaboration_activation::{associations, matching};
use crate::Host;
use collaboration::{FrameEvidence, MeasuredFootprint, PreparedImport};
use psf_guard_quality::astrometry::{wcs_from_response, AstrometrySolutionResponse};
use psf_stacking::ids::DatabaseId;
use std::collections::{BTreeMap, BTreeSet};
pub mod automatic;
pub mod measurements;
pub(in crate::collaboration_auth) use automatic::{
    automatic, transfer_selections, AutomaticCursor, AutomaticResult,
};

pub struct CatalogFrames {
    pub frames: Vec<FrameEvidence>,
    director: Vec<DirectorCapture>,
}

pub struct DirectorCapture {
    pub id: Uuid,
    pub goal: Uuid,
    pub assignment_start_ms: u64,
    pub assignment_end_ms: Option<u64>,
    pub captured_at_ms: u64,
    pub exposure_ms: u64,
}

impl DirectorCapture {
    pub fn matches(&self, receipt: &psf_guard_director_meta::inbox::Receipt) -> bool {
        let attempt = &receipt.payload["attempt"];
        let evidence = &attempt["evidence"];
        let Some(reserved) = attempt["reserved_at_ms"].as_u64() else {
            return false;
        };
        let Some(elapsed) = evidence["elapsed_ms"].as_u64() else {
            return false;
        };
        // Native triggers may run between reservation and exposure. elapsed
        // measures capture/save, not that intervening autofocus or flip.
        receipt.state == "saved"
            && Uuid::parse_str(&receipt.capture_id).ok() == Some(self.id)
            && Uuid::parse_str(&receipt.goal_id).ok() == Some(self.goal)
            && attempt["capture_id"]
                .as_str()
                .and_then(|v| Uuid::parse_str(v).ok())
                == Some(self.id)
            && attempt["goal_id"]
                .as_str()
                .and_then(|v| Uuid::parse_str(v).ok())
                == Some(self.goal)
            && evidence["state"] == "saved"
            && evidence["image_id"]
                .as_str()
                .and_then(|v| Uuid::parse_str(v).ok())
                == Some(self.id)
            && reserved >= self.assignment_start_ms
            && self.assignment_end_ms.is_none_or(|end| reserved < end)
            && self.captured_at_ms >= reserved.saturating_sub(2000)
            && elapsed.saturating_add(2000) >= self.exposure_ms
    }
}

/// A catalog a contribution report can draw its frames from.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationReportCatalog")]
struct ReportCatalog {
    id: DatabaseId,
    name: String,
}

/// An imported share a contribution report can answer.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationReportImport")]
struct ReportImport {
    id: Uuid,
    name: Option<String>,
    night: String,
    panels: Vec<u32>,
}

/// Where the browser chooses what a contribution report covers.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationReportInputs")]
struct ReportCandidates {
    catalogs: Vec<ReportCatalog>,
    imports: Vec<ReportImport>,
}

/// An accepted frame of the night that a contribution report could
/// include, with the panel of the share it matches.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationCandidateImage")]
struct CandidateImage {
    guid: Uuid,
    filter: String,
    captured_at: i64,
    target: String,
    file: String,
    panel: Option<u32>,
    source_digest: Option<String>,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationCandidateImages")]
struct CandidateImages {
    images: Vec<CandidateImage>,
}

/// A contribution report and the frames it covers, for review.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationReportReview")]
struct ReportReview {
    report: collaboration::ContributionReport,
    image_guids: Vec<Uuid>,
    review_digest: String,
}

/// A reviewed contribution report, queued for the next check-in.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "CollaborationReportQueued")]
struct ReportQueued {
    queued: psf_guard_director_meta::collaboration::QueuedReport,
    report: collaboration::ContributionReport,
    review_digest: String,
}

const IMAGE_SELECT: &str = "SELECT ai.Id,ai.projectId,ai.targetId,ai.acquireddate,ai.filtername,ai.gradingStatus,ai.metadata,ai.profileId,ai.guid,t.name,t.guid FROM acquiredimage ai";

fn image_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<psf_stacking::models::AcquiredImage> {
    Ok(psf_stacking::models::AcquiredImage {
        id: row.get(0)?,
        project_id: row.get(1)?,
        target_id: row.get(2)?,
        acquired_date: row.get(3)?,
        filter_name: row.get(4)?,
        grading_status: row.get(5)?,
        metadata: row.get(6)?,
        profile_id: row.get(7)?,
        guid: row.get(8)?,
        reject_reason: None,
    })
}

pub(in crate::collaboration_auth) fn saved_path(
    catalog: &dyn Catalog,
    image: &psf_stacking::models::AcquiredImage,
    target: &str,
) -> Result<std::path::PathBuf, Failure> {
    let metadata: Value = serde_json::from_str(&image.metadata).map_err(|_| held())?;
    let filename = metadata["FileName"]
        .as_str()
        .and_then(|file| file.rsplit(['/', '\\']).next())
        .filter(|file| !file.is_empty())
        .ok_or_else(held)?;
    catalog
        .find_fits_file(image, target, filename)
        .map_err(|_| held())
}

#[derive(Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "ContributionSelection")]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub import_id: Uuid,
    pub catalog: DatabaseId,
    pub panel: u32,
    pub image_guids: Vec<Uuid>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub source_digest: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub observing_night: Option<String>,
}
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<ReportCandidates>(),
        declaration::<ReportCatalog>(),
        declaration::<ReportImport>(),
        declaration::<CandidateImages>(),
        declaration::<CandidateImage>(),
        declaration::<automatic::AutomaticResult>(),
        declaration::<ReportReview>(),
        declaration::<ReportQueued>(),
        declaration::<Selection>(),
    ]
};

fn held() -> Failure {
    Failure(StatusCode::UNPROCESSABLE_ENTITY,"Report held: select accepted, saved images with stable GUIDs, matching exposures and fresh pixel solves; required calibration evidence must be present")
}
pub async fn inputs<S: Host>(
    state: &S,
    service: Arc<Service>,
    b: &ConnectionBinding,
) -> Result<Value, Failure> {
    let catalogs = background::catalogs(state, service.clone(), b.rig_id).await?;
    if catalogs.len() != 1 {
        return Err(Failure(
            StatusCode::CONFLICT,
            "This rig must have exactly one available database before preparing reports",
        ));
    }
    let catalogs = catalogs
        .into_iter()
        .map(|(_, c)| ReportCatalog {
            id: c.catalog().id.clone(),
            name: c.catalog().name.clone(),
        })
        .collect::<Vec<_>>();
    let id = b.id;
    service
        .query(move |s| {
            let imports = s
                .collaboration_imports_for_connection(id)?
                .into_iter()
                .map(|i| ReportImport {
                    id: i.plan.import_id(),
                    name: i.plan.share().name.clone(),
                    night: i.plan.night().to_owned(),
                    panels: i.plan.share().panel_order.clone(),
                })
                .collect::<Vec<_>>();
            Ok(ReportCandidates { catalogs, imports })
        })
        .await
        .map_err(Failure::from)
        .and_then(reply)
}
pub async fn candidates<S: Host>(
    state: &S,
    service: Arc<Service>,
    b: &ConnectionBinding,
    import_id: Uuid,
    slug: &DatabaseId,
    observing_night: Option<&str>,
) -> Result<Value, Failure> {
    let catalog = state.get_database(slug).ok_or(Error::Missing)?;
    let path = catalog.catalog().database_path.clone();
    let instance = service.instance_id;
    let identity = blocking(move || identity_of(instance, &path)).await?;
    let source = b.source().map_err(Error::from)?;
    let rig = b.rig_id;
    let import = service
        .query(move |s| {
            if s.catalog_rig(identity.id)?.is_none_or(|r| r.rig.id != rig) {
                return Err(StoreError::Conflict);
            }
            let import = s
                .collaboration_import(import_id)?
                .ok_or(StoreError::NotFound)?;
            if import.rig_id != rig || import.plan.source() != &source {
                return Err(StoreError::Conflict);
            }
            Ok(import.plan)
        })
        .await?;
    let (start, end) = night_bounds(observing_night.unwrap_or(import.night()))?;
    blocking(move||{
        let conn=psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(catalog.catalog().database_path.as_str(),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_|held())?;
        conn.busy_timeout(Duration::from_secs(2)).map_err(|_|held())?;
        let links=associations(&conn,import_id).map_err(|_|held())?;
        let tail=if links.is_empty() { "JOIN target t ON t.Id=ai.targetId WHERE ai.gradingStatus=1 AND ai.guid IS NOT NULL AND ai.acquireddate>=?1 AND ai.acquireddate<?2 ORDER BY ai.acquireddate,ai.Id LIMIT 4097" }
            else { "JOIN target t ON t.Id=ai.targetId WHERE ai.gradingStatus=1 AND ai.guid IS NOT NULL AND ai.acquireddate>=?1 AND ai.acquireddate<?2 AND EXISTS(SELECT 1 FROM psf_guard_collaboration_plan p WHERE p.import_id=?3 AND p.target_guid=t.guid COLLATE NOCASE) ORDER BY ai.acquireddate,ai.Id LIMIT 4097" };
        let mut statement=conn.prepare(&format!("{IMAGE_SELECT} {tail}")).map_err(|_|held())?;
        let mut result=Vec::new();
        let mut args=vec![rusqlite::types::Value::Integer(start),rusqlite::types::Value::Integer(end)];
        if !links.is_empty() { args.push(import_id.to_string().into()); }
        let rows=statement.query_map(rusqlite::params_from_iter(args),|r|Ok((image_row(r)?,r.get::<_,String>(9)?,r.get::<_,Option<String>>(10)?))).map_err(|_|held())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_|held())?;
        if rows.len()>4096 {return Err(Failure(StatusCode::UNPROCESSABLE_ENTITY,"Too many candidate images; narrow this catalog before preparing a report"));}
        drop(statement);
        drop(conn);
        for (image,target,target_guid) in rows {
            let Some(time)=image.acquired_date else {continue;};
            let matches=matching(&links,target_guid.as_deref().unwrap_or(""),&image.filter_name,time);
            if !links.is_empty() && matches.len()!=1 {continue;}
            let Some(guid)=image.guid.as_deref().and_then(|g|Uuid::parse_str(g).ok()) else {continue;};
            let Ok(path)=saved_path(&catalog,&image,&target) else {continue;};
            let name=path.file_name().and_then(|s|s.to_str()).unwrap_or("Unknown file");
            result.push(CandidateImage {
                guid,
                filter: image.filter_name.clone(),
                captured_at: time,
                target: target.clone(),
                file: name.to_owned(),
                panel: matches.first().map(|a| a.panel),
                source_digest: matches.first().map(|a| a.source_digest.clone()),
            });
        }
        reply(CandidateImages { images: result })
    }).await?
}
pub(in crate::collaboration_auth) fn night_bounds(night: &str) -> Result<(i64, i64), Failure> {
    psf_guard_director_interop::astrocollab::validate_night(night).map_err(|_| invalid())?;
    let date = chrono::NaiveDate::parse_from_str(night, "%Y-%m-%d")
        .map_err(|_| invalid())?
        .and_hms_opt(0, 0, 0)
        .ok_or_else(invalid)?
        .and_utc()
        .timestamp();
    // Rig-local observing nights can straddle UTC dates. This is a plausibility
    // bound, not assignment expiry; the operator reviews the actual night.
    Ok((date - 12 * 3600, date + 60 * 3600))
}
pub async fn review<S: Host>(
    state: &S,
    service: Arc<Service>,
    b: &ConnectionBinding,
    selection: Selection,
    expected: Option<String>,
) -> Result<Value, Failure> {
    if selection.image_guids.is_empty()
        || selection.image_guids.len() > collaboration::MAX_REPORT_FRAMES
        || selection.image_guids.iter().any(Uuid::is_nil)
        || selection.image_guids.iter().collect::<BTreeSet<_>>().len()
            != selection.image_guids.len()
    {
        return Err(invalid());
    }
    let catalog = state
        .get_database(&selection.catalog)
        .ok_or(Error::Missing)?;
    let instance = service.instance_id;
    let path = catalog.catalog().database_path.clone();
    let identity = blocking(move || identity_of(instance, &path)).await?;
    let import_id = selection.import_id;
    let rig = b.rig_id;
    let source = b.source().map_err(Error::from)?;
    let source_digest = selection.source_digest.clone();
    let import = service
        .clone()
        .query(move |s| {
            if s.catalog_rig(identity.id)?.is_none_or(|r| r.rig.id != rig) {
                return Err(StoreError::Conflict);
            }
            let import = match source_digest.as_deref() {
                Some(digest) => s.collaboration_import_revision(import_id, digest)?,
                None => s.collaboration_import(import_id)?,
            }
            .ok_or(StoreError::NotFound)?;
            if import.rig_id != rig || import.plan.source() != &source {
                return Err(StoreError::Conflict);
            }
            Ok(import.plan)
        })
        .await?;
    let (finalized, review_digest, director) = blocking(move || {
        let extracted = frames(&catalog, &import, &selection)?;
        let frames = extracted.frames;
        let night = selection
            .observing_night
            .as_deref()
            .unwrap_or(import.night());
        let finalized = collaboration::finalize_contribution_for_night(&import, &frames, night)
            .map_err(|_| held())?;
        let digest =
            collaboration::digest(&serde_json::to_vec(&(night, &frames)).map_err(|_| held())?);
        Ok::<_, Failure>((finalized, digest, extracted.director))
    })
    .await??;
    if !director.is_empty() {
        let matched = service
            .clone()
            .query(move |store| {
                let ids = director.iter().map(|c| c.id).collect::<Vec<_>>();
                let receipts = store.saved_receipts_for_captures(rig, &ids)?;
                let mut by_capture = BTreeMap::<Uuid, Vec<_>>::new();
                for receipt in &receipts {
                    if let Ok(id) = Uuid::parse_str(&receipt.capture_id) {
                        by_capture.entry(id).or_default().push(receipt);
                    }
                }
                Ok(director.iter().all(|capture| {
                    by_capture
                        .get(&capture.id)
                        .is_some_and(|found| found.len() == 1 && capture.matches(found[0]))
                }))
            })
            .await?;
        if !matched {
            return Err(Failure(StatusCode::UNPROCESSABLE_ENTITY, "Director capture check-in is missing or does not match this assignment; check in and review again"));
        }
    }
    let payload = finalized.report().clone();
    let images = finalized.images().to_vec();
    if let Some(expected) = expected {
        if expected != review_digest {
            return Err(Failure(
                StatusCode::CONFLICT,
                "Image evidence changed; review the contribution again",
            ));
        }
        let now = now_ms()?;
        let queued = service
            .run(move |s| s.queue_collaboration_report(&finalized, now))
            .await?;
        return reply(ReportQueued {
            queued,
            report: payload,
            review_digest,
        });
    }
    reply(ReportReview {
        report: payload,
        image_guids: images,
        review_digest,
    })
}
pub fn frames(
    catalog: &dyn Catalog,
    import: &PreparedImport,
    selection: &Selection,
) -> Result<CatalogFrames, Failure> {
    let conn = psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
        catalog.catalog().database_path.as_str(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| held())?;
    conn.busy_timeout(Duration::from_secs(2))
        .map_err(|_| held())?;
    let links = associations(&conn, import.import_id()).map_err(|_| held())?;
    let rows = selected_rows(&conn, &selection.image_guids)?;
    drop(conn);
    let mut solutions = Vec::new();
    let mut frames = Vec::new();
    let mut director = Vec::new();
    let mut fingerprints = BTreeSet::new();
    for (guid, (image, target, target_guid)) in rows {
        if image.grading_status != 1 {
            return Err(held());
        }
        let metadata: Value = serde_json::from_str(&image.metadata).map_err(|_| held())?;
        let path =
            dunce::canonicalize(saved_path(catalog, &image, &target)?).map_err(|_| held())?;
        let id = image.id;
        let captured = image.acquired_date;
        let filter = image.filter_name;
        let analysis = catalog
            .astrometry_evidence()
            .evidence_for_source(catalog.catalog().cache_dir_path.as_path(), id, None)
            .ok_or_else(held)?;
        if dunce::canonicalize(&analysis.source_fingerprint.canonical_path).map_err(|_| held())?
            != path
        {
            return Err(held());
        }
        let solution = analysis.solution.ok_or_else(held)?;
        let fingerprint = collaboration::digest(
            &serde_json::to_vec(&analysis.source_fingerprint).map_err(|_| held())?,
        );
        if !fingerprints.insert(fingerprint.clone()) {
            return Err(held());
        }
        let frame_header = seiza_image_io::read_header(&path).map_err(|_| held())?;
        let headers = psf_stacking::astrometry_headers::FitsAstrometryHeaders::from_headers(
            &frame_header.cards,
        );
        let class = psf_studio_core::image_io::classify_frame(&path, &path, &frame_header);
        if class.kind == psf_studio_core::image_io::FrameKind::Integration {
            return Err(held());
        }
        let calibrated = class.evidence == psf_studio_core::image_io::KindEvidence::Header
            && class
                .steps
                .contains(psf_studio_core::image_io::ProcessingSteps::CALIBRATED);
        // Describe the saved pixels, not the rig's current camera configuration.
        let frame_colour = frame_is_colour(&frame_header);
        if catalog
            .astrometry_evidence()
            .evidence_for_source(catalog.catalog().cache_dir_path.as_path(), id, None)
            .is_none_or(|current| current.source_fingerprint != analysis.source_fingerprint)
        {
            return Err(held());
        }
        let exposure = headers
            .exposure_seconds
            .as_ref()
            .map(|v| v.value)
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 86400.0)
            .ok_or_else(held)?;
        let capture_id = measurements::director_capture(&frame_header).map_err(|_| held())?;
        let mut assignment = None;
        if !links.is_empty() {
            let matches = matching(
                &links,
                target_guid.as_deref().unwrap_or(""),
                &filter,
                captured.ok_or_else(held)?,
            );
            if matches.len() != 1
                || matches[0].source_digest != import.digest()
                || matches[0].panel != selection.panel
                || !collaboration::exposure_matches(
                    matches[0].exposure_ms,
                    (exposure * 1000.0).round() as u64,
                )
            {
                return Err(held());
            }
            assignment = Some(matches[0]);
        }
        let captured = captured.ok_or_else(held)?;
        if let Some(id) = capture_id {
            let assignment = assignment.ok_or_else(held)?;
            director.push(DirectorCapture {
                id,
                goal: Uuid::parse_str(&assignment.exposureplan_guid).map_err(|_| held())?,
                assignment_start_ms: assignment.start_at_ms,
                assignment_end_ms: assignment.end_at_ms,
                captured_at_ms: captured
                    .checked_mul(1000)
                    .and_then(|t| u64::try_from(t).ok())
                    .ok_or_else(held)?,
                exposure_ms: (exposure * 1000.0).round() as u64,
            });
        }
        // The actual observing night is reviewed independently of when the
        // assignment was dealt. Do not relabel delayed captures as that night.
        let (start, end) = night_bounds(
            selection
                .observing_night
                .as_deref()
                .unwrap_or(import.night()),
        )?;
        if !(start..end).contains(&captured) {
            return Err(held());
        }
        let number = |key: &str| {
            metadata[key]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
        };
        let (moon_illumination, moon_separation_degrees) = measurements::moon(
            &headers,
            captured,
            exposure,
            psf_guard_director_core::visibility::IcrsPosition {
                ra_degrees: solution.center_ra_deg,
                dec_degrees: solution.center_dec_deg,
            },
        );
        frames.push(FrameEvidence {
            capture_id: capture_id
                .unwrap_or_else(|| Uuid::new_v5(&Uuid::NAMESPACE_OID, guid.as_bytes())),
            image_guid: guid,
            source_digest: import.digest().into(),
            panel_index: selection.panel,
            filter,
            exposure_ms: (exposure * 1000.0).round() as u64,
            saved: true,
            accepted: true,
            finalized: true,
            image_fingerprint: fingerprint.clone(),
            solve_fingerprint: fingerprint,
            solved_footprint: MeasuredFootprint {
                ra: solution.center_ra_deg,
                dec: solution.center_dec_deg,
                width: 1.0,
                height: 1.0,
                rotation: 0.0,
            },
            scale_arcsec: Some(solution.pixel_scale_arcsec_per_pixel),
            focal_length_mm: headers.focal_length_mm.map(|v| v.value),
            hfr_arcsec: if class.kind.is_derivative() {
                None
            } else {
                measurements::number(&frame_header, "PGHFR", 0.0, 1e6)
                    .or_else(|| number("HFR"))
                    .map(|hfr| hfr * solution.pixel_scale_arcsec_per_pixel)
            },
            guide_rms_arcsec: measurements::number(&frame_header, "PGGRMS", 0.0, 1e6),
            moon_illumination,
            moon_separation_degrees,
            calibrated,
            bandpass_nm: measurements::bandpass(&frame_header),
            colour: frame_colour,
        });
        solutions.push(solution);
    }
    let footprint = common_footprint(&solutions).ok_or_else(held)?;
    for frame in &mut frames {
        frame.solved_footprint = footprint.clone();
    }
    frames.sort_by_key(|f| f.image_guid);
    Ok(CatalogFrames { frames, director })
}

pub(in crate::collaboration_auth) type SelectedRow = (
    Uuid,
    (psf_stacking::models::AcquiredImage, String, Option<String>),
);

pub fn selected_rows(
    conn: &rusqlite::Connection,
    guids: &[Uuid],
) -> Result<Vec<SelectedRow>, Failure> {
    let selected = guids.iter().copied().collect::<BTreeSet<_>>();
    if selected.len() != guids.len()
        || selected.is_empty()
        || selected.len() > collaboration::MAX_REPORT_FRAMES
    {
        return Err(invalid());
    }
    let encoded = serde_json::to_string(&selected).map_err(|_| invalid())?;
    // TS has no GUID index. Read the table once rather than once per frame.
    let mut statement = conn
        .prepare(&format!(
            "{IMAGE_SELECT} LEFT JOIN target t ON t.Id=ai.targetId
        WHERE ai.guid COLLATE NOCASE IN (SELECT value FROM json_each(?1)) LIMIT ?2"
        ))
        .map_err(|_| held())?;
    let rows = statement
        .query_map(
            rusqlite::params![encoded, (selected.len() + 1) as i64],
            |r| {
                Ok((
                    image_row(r)?,
                    r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(10)?,
                ))
            },
        )
        .map_err(|_| held())?;
    let mut found = BTreeMap::new();
    for row in rows {
        let row = row.map_err(|_| held())?;
        let guid = row
            .0
            .guid
            .as_deref()
            .and_then(|g| Uuid::parse_str(g).ok())
            .ok_or_else(held)?;
        if !selected.contains(&guid) || found.insert(guid, row).is_some() {
            return Err(held());
        }
    }
    if found.len() != selected.len() {
        return Err(held());
    }
    Ok(found.into_iter().collect())
}
/// Whether a frame holds colour: three planes, or a Bayer pattern under
/// `BAYERPAT` or `COLORTYP`, however it is written (`'RGGB'`, `RGGB` without
/// quotes, `'rg gb'`).
pub fn frame_is_colour(header: &seiza_image_io::FitsHeader) -> bool {
    use seiza_fits::HeaderValue;
    header.cards.iter().any(|(key, value)| match value {
        HeaderValue::String(word) | HeaderValue::Raw(word) => {
            seiza_fits::BAYER_KEYWORDS
                .iter()
                .any(|keyword| key.eq_ignore_ascii_case(keyword))
                && seiza_fits::BayerPattern::parse(word).is_some()
        }
        HeaderValue::Integer(channels) => key == "NAXIS3" && *channels >= 3,
        _ => false,
    })
}
/// Find a conservative north-up square contained in every fresh TAN solution.
/// Seiza owns the projection. A fixed one-percent margin keeps numerical and
/// image-boundary errors out of reported coverage; disjoint fields are held.
pub fn common_footprint(solutions: &[AstrometrySolutionResponse]) -> Option<MeasuredFootprint> {
    let first = solutions.first()?;
    let ra = first.center_ra_deg;
    let dec = first.center_dec_deg;
    if !ra.is_finite() || !dec.is_finite() || dec.abs() > 85.0 {
        return None;
    }
    let wcs: Vec<_> = solutions
        .iter()
        .map(|s| (wcs_from_response(&s.wcs), s.image_width, s.image_height))
        .collect();
    let contains = |half: f64| {
        // Sample edges as well as corners: constant-declination edges curve in TAN.
        (-8..=8).all(|ix| {
            (-8..=8).all(|iy| {
                let x = f64::from(ix) / 8.0;
                let y = f64::from(iy) / 8.0;
                let corner_ra = (ra + x * half / dec.to_radians().cos()).rem_euclid(360.0);
                let corner_dec = dec + y * half;
                wcs.iter().all(|(w, width, height)| {
                    w.world_to_pixel(corner_ra, corner_dec)
                        .is_some_and(|(px, py)| {
                            px.is_finite()
                                && py.is_finite()
                                && px >= 1.0
                                && py >= 1.0
                                && px < *width as f64 - 2.0
                                && py < *height as f64 - 2.0
                        })
                })
            })
        })
    };
    if !contains(0.0) {
        return None;
    }
    let (mut low, mut high) = (0.0, 15.0);
    for _ in 0..48 {
        let middle = (low + high) / 2.0;
        if contains(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    let side = low * 1.98;
    if side < 0.00001 {
        return None;
    }
    Some(MeasuredFootprint {
        ra,
        dec,
        width: side,
        height: side,
        rotation: 0.0,
    })
}
