use super::*;
use crate::collaboration_activation::{associations, matching};
use crate::Host;
use psf_guard_director_interop::collaboration::PreparedImport;
use psf_stacking::calibration::{self, CalibrationKind, LibrarySnapshot};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

fn held(message: &'static str) -> Failure {
    Failure(StatusCode::UNPROCESSABLE_ENTITY, message)
}

pub async fn context<S: Host>(
    state: &Arc<S>,
    service: Arc<Service>,
    b: &ConnectionBinding,
    selection: &Selection,
) -> Result<(Arc<dyn Catalog>, PreparedImport), Failure> {
    let catalog = state
        .get_database(&selection.catalog)
        .ok_or(Error::Missing)?;
    let path = catalog.catalog().database_path.clone();
    let instance = service.instance_id;
    let identity = blocking(move || identity_of(instance, &path)).await?;
    let (rig, source, import_id, digest) = (
        b.rig_id,
        b.source().map_err(Error::from)?,
        selection.import_id,
        selection.source_digest.clone(),
    );
    let import = service
        .query(move |s| {
            if s.catalog_rig(identity.id)?.is_none_or(|r| r.rig.id != rig) {
                return Err(StoreError::Conflict);
            }
            let import = if let Some(digest) = digest {
                s.collaboration_import_revision(import_id, &digest)?
            } else {
                s.collaboration_import(import_id)?
            }
            .ok_or(StoreError::NotFound)?;
            if import.rig_id != rig || import.plan.source() != &source {
                return Err(StoreError::Conflict);
            }
            Ok(import.plan)
        })
        .await?;
    Ok((catalog, import))
}

fn rows(
    catalog: &dyn Catalog,
    import: &PreparedImport,
    selection: &Selection,
) -> Result<Vec<evidence::SelectedRow>, Failure> {
    let conn = psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
        catalog.catalog().database_path.as_str(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| invalid())?;
    let rows = evidence::selected_rows(&conn, &selection.image_guids)?;
    let links = associations(&conn, import.import_id()).map_err(|_| invalid())?;
    if links.is_empty() {
        return Err(held(
            "Activate this visit before uploading its files; target identity is required",
        ));
    }
    let night = selection
        .observing_night
        .as_deref()
        .unwrap_or(import.night());
    psf_guard_director_interop::astrocollab::validate_night(night).map_err(|_| invalid())?;
    for (_, (image, _, target_guid)) in &rows {
        if image.grading_status != 1 {
            return Err(held(
                "A selected image is no longer accepted; review the package again",
            ));
        }
        let matched = matching(
            &links,
            target_guid.as_deref().unwrap_or(""),
            &image.filter_name,
            image.acquired_date.ok_or_else(invalid)?,
        );
        let (start, end) = super::super::workflows::evidence::night_bounds(night)?;
        if !(start..end).contains(&image.acquired_date.ok_or_else(invalid)?) {
            return Err(held(
                "A selected image is outside the reviewed observing night",
            ));
        }
        if matched.len() != 1
            || matched[0].source_digest != import.digest()
            || matched[0].panel != selection.panel
        {
            return Err(held(
                "A selected image does not belong to this assignment and panel",
            ));
        }
    }
    if rows
        .iter()
        .map(|(_, r)| r.0.target_id)
        .collect::<BTreeSet<_>>()
        .len()
        != 1
        || rows
            .iter()
            .map(|(_, r)| r.0.filter_name.clone())
            .collect::<BTreeSet<_>>()
            .len()
            != 1
    {
        return Err(held("Select one target and filter per transfer package"));
    }
    Ok(rows)
}

pub fn outputs(
    catalog: &dyn Catalog,
    import: &PreparedImport,
    selection: &Selection,
) -> Result<Outputs, Failure> {
    let rows = rows(catalog, import, selection)?;
    let image = &rows.first().ok_or_else(invalid)?.1 .0;
    let ids = rows
        .iter()
        .map(|(_, r)| r.0.id)
        .collect::<BTreeSet<_>>();
    let entries = catalog.contribution_outputs(image.project_id, image.target_id);
    let outputs = entries
        .into_iter()
        .filter(|e| e.filter_name.eq_ignore_ascii_case(&image.filter_name))
        .map(|e| {
            let membership = e
                .frames
                .iter()
                .filter(|f| matches!(f.disposition.as_str(), "reference" | "accepted"))
                .map(|f| psf_stacking::ids::ImageId::from(f.image_id))
                .collect::<BTreeSet<_>>();
            let program = if e.imported { "WBPP" } else { "PSF Guard" };
            OutputChoice {
                label: format!("{program} · {} · {}", e.target_name, e.filter_name),
                job_id: e.job_id,
                group_index: e.group_index,
                revision: e.artifact_revision,
                wbpp: e.imported,
                matches_selection: membership == ids,
            }
        })
        .collect();
    Ok(Outputs { outputs })
}

/// Metadata-only revalidation uses the same selection as preparation, without
/// hashing every source again for each file in a large package.
type Manifest = (Value, Vec<(String, PathBuf)>, Vec<String>);

pub fn manifest(
    catalog: &dyn Catalog,
    import: &PreparedImport,
    request: &Request,
    stopping: impl Fn() -> bool,
) -> Result<Manifest, Failure> {
    let rows = rows(catalog, import, &request.selection)?;
    let conn = psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
        catalog.catalog().database_path.as_str(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| invalid())?;
    let library = LibrarySnapshot::load(&conn).map_err(|_| invalid())?;
    let links = associations(&conn, import.import_id()).map_err(|_| invalid())?;
    let tree = catalog
        .get_directory_tree()
        .map_err(|_| held("Image folders are unavailable"))?;
    let nights = calibration::Nights::load(&conn);
    let mut associations = Vec::new();
    let mut calibration_sets = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut review_reasons = BTreeSet::new();
    let mut warnings=vec!["Starfront does not yet receive which calibration each light used. PSF Guard keeps that record on this server.".to_owned()];
    for (guid, (image, target, target_guid)) in &rows {
        if stopping() {
            return Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Package preparation stopped for application shutdown",
            ));
        }
        let path = evidence::saved_path(catalog, image, target).map_err(|_| {
            Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "A selected image has not arrived; retry scheduled",
            )
        })?;
        let light = psf_stacking::frame_headers::read_frame_meta(&path);
        if !light.readable {
            return Err(held("A selected image header is unreadable"));
        }
        let matched = matching(
            &links,
            target_guid.as_deref().unwrap_or(""),
            &image.filter_name,
            image.acquired_date.ok_or_else(invalid)?,
        );
        let exposure_ms = light
            .exposure_s
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 86400.0)
            .map(|v| (v * 1000.0).round() as u64);
        if matched.len() != 1
            || exposure_ms.is_none_or(|ms| {
                !psf_guard_director_interop::collaboration::exposure_matches(
                    matched[0].exposure_ms,
                    ms,
                )
            })
        {
            return Err(held(
                "A selected frame's exposure does not match its assignment",
            ));
        }
        let selected = library.select(&light);
        let gap = calibration::calibration_gap(&conn, &light, &selected, &nights)
            .map_err(|_| invalid())?;
        if request.output.is_none() && gap.is_some() && calibration::exclude_uncalibrated_enabled()
        {
            return Err(held(
                "A selected light would be left out by the calibration export policy",
            ));
        }
        if request.output.is_none() && gap.is_some() {
            review_reasons.insert("Some lights have incomplete calibration. Review the selected files before uploading.".to_owned());
        }
        if request.output.is_none() && selected.flat_basis.correction().is_some() {
            return Err(held("This package needs corrected flats. Select an existing PSF Guard or WBPP stack instead of raw files"));
        }
        let mut selected = selected;
        if calibration::remap_missing_sources(&mut selected, Some(&tree)) > 0
            && request.output.is_none()
        {
            return Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Matched calibration files are missing; retry scheduled",
            ));
        }
        let selected = calibration::delivery_selection(selected);
        let mut kinds = BTreeMap::<String, Vec<String>>::new();
        for (kind, frames) in [
            (CalibrationKind::Bias, &selected.bias),
            (CalibrationKind::Dark, &selected.dark),
            (CalibrationKind::DarkFlat, &selected.dark_flat),
            (CalibrationKind::Flat, &selected.flat),
        ] {
            let wire = if kind == CalibrationKind::DarkFlat {
                "darkflat"
            } else {
                kind.as_str()
            };
            for frame in frames {
                kinds
                    .entry(wire.into())
                    .or_default()
                    .push(frame.frame_uuid.clone());
                if request.output.is_none() {
                    files.insert((wire.to_owned(), frame.source_path.clone()), ());
                }
            }
        }
        let calibration_set = json!({"calibration":kinds,"flat_basis":selected.flat_basis,"rules_digest":selected.rules.matching_digest(),"rules":selected.rules.notes(),"gap":gap});
        let key = psf_guard_director_interop::collaboration::digest(
            &serde_json::to_vec(&calibration_set).map_err(|_| invalid())?,
        );
        calibration_sets
            .entry(key.clone())
            .or_insert(calibration_set);
        associations.push(json!({"image_guid":guid,"image_id":image.id,"grade":image.grading_status,
            "target_guid":target_guid,"target_id":image.target_id,"filter":image.filter_name,
            "captured_at":image.acquired_date,"profile_id":image.profile_id,"exposure_seconds":light.exposure_s,
            "source":stamp(&path)?,"calibration_set":key}));
        if request.output.is_none() {
            files.insert(("light".to_owned(), path), ());
        }
    }
    let mut output_manifest = Value::Null;
    if let Some(output) = &request.output {
        let image = &rows[0].1 .0;
        let entry = catalog
            .contribution_outputs(image.project_id, image.target_id)
            .into_iter()
            .find(|e| {
                e.job_id == output.job_id
                    && e.group_index == output.group_index
                    && e.artifact_revision == output.revision
                    && e.filter_name.eq_ignore_ascii_case(&image.filter_name)
            })
            .ok_or_else(|| held("The selected stack changed or is unavailable; select it again"))?;
        if entry.imported {
            if !request.confirm_wbpp_membership {
                return Err(held("Confirm the WBPP stack contains the selected contribution images. WBPP does not record exact input membership"));
            }
            warnings.push("PSF Guard cannot check which images went into a WBPP stack. Uploading it adds no exposure credit.".into());
        } else {
            let integrated = entry
                .frames
                .iter()
                .filter(|f| matches!(f.disposition.as_str(), "reference" | "accepted"))
                .map(|f| psf_stacking::ids::ImageId::from(f.image_id))
                .collect::<BTreeSet<_>>();
            if integrated != rows.iter().map(|(_, r)| r.0.id).collect() {
                return Err(held(
                    "Select exactly the accepted images integrated in this PSF Guard stack",
                ));
            }
            for (_, (image, target, _)) in &rows {
                let path = evidence::saved_path(catalog, image, target)?;
                let fingerprint = psf_stacking::stacking::source_fingerprint(&path);
                if entry
                    .frames
                    .iter()
                    .filter(|f| psf_stacking::ids::ImageId::from(f.image_id) == image.id)
                    .all(|f| f.source_fingerprint.as_deref() != Some(&fingerprint))
                {
                    return Err(held("A stack input changed or has no saved fingerprint; rebuild the stack before uploading"));
                }
            }
        }
        output_manifest = json!({"job_id":entry.job_id,"revision":entry.artifact_revision,"group":entry.group,"wbpp":entry.imported_from,"source":stamp(&entry.path)?});
        files.insert(("light".to_owned(), entry.path), ());
        warnings.push(
            "This is a stack, not a raw exposure, so uploading it creates no contribution report."
                .into(),
        );
    }
    let paths = files.into_keys().collect::<Vec<_>>();
    warnings.extend(review_reasons.iter().cloned());
    let stamps = paths
        .iter()
        .map(|(kind, path)| Ok(json!({"kind":kind,"source":stamp(path)?})))
        .collect::<Result<Vec<_>, Failure>>()?;
    Ok((
        json!({"version":1,"task":import.share().task_id,"source_digest":import.digest(),"night":request.selection.observing_night,
        "panel":request.selection.panel,"lights":associations,"calibration_sets":calibration_sets,"output":output_manifest,"files":stamps,"review_reasons":review_reasons}),
        paths,
        warnings,
    ))
}

pub fn source_version(source: &Value) -> Result<String, Failure> {
    Ok(psf_guard_director_interop::collaboration::digest(
        &serde_json::to_vec(source).map_err(|_| invalid())?,
    ))
}

/// Admission uses cheap filesystem stamps, never a read of every old frame.
/// Delivery still hashes the bytes and records that content revision.
pub fn source_versions(
    catalog: &dyn Catalog,
    selection: &Selection,
) -> Result<BTreeMap<Uuid, String>, Failure> {
    let conn = psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
        catalog.catalog().database_path.as_str(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| invalid())?;
    let mut versions = BTreeMap::new();
    for ids in selection
        .image_guids
        .chunks(psf_guard_director_interop::collaboration::MAX_REPORT_FRAMES)
    {
        for (guid, (image, target, _)) in evidence::selected_rows(&conn, ids)? {
            if let Ok(source) =
                evidence::saved_path(catalog, &image, &target).and_then(|path| stamp(&path))
            {
                versions.insert(guid, source_version(&source)?);
            }
        }
    }
    Ok(versions)
}

fn stamp(path: &std::path::Path) -> Result<Value, Failure> {
    let meta = std::fs::metadata(path)
        .map_err(|_| held("A package source file is unavailable; originals were not changed"))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(held("A package source is not a completed file"));
    }
    Ok(
        json!({"path":path,"bytes":meta.len(),"modified":meta.modified().ok().and_then(|m|m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d|d.as_nanos().to_string())}),
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn hash_file(path: &std::path::Path) -> Result<(String, u64, u128), Failure> {
    hash_with_stop(path, || false)
}

fn hash_with_stop(
    path: &std::path::Path,
    stopping: impl Fn() -> bool,
) -> Result<(String, u64, u128), Failure> {
    seiza_image_io::read_header(path)
        .map(|header| header.cards)
        .map_err(|_| held("A package source is not a readable FITS/XISF frame"))?;
    let before = stamp(path)?;
    let mut file =
        std::fs::File::open(path).map_err(|_| held("A package source file is unavailable"))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        if stopping() {
            return Err(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "File preparation stopped for application shutdown",
            ));
        }
        let n = file
            .read(&mut buffer)
            .map_err(|_| held("Could not read a package file"))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if stamp(path)? != before {
        return Err(held("A source file changed while preparing the transfer"));
    }
    let digest = hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok((
        digest,
        before["bytes"].as_u64().ok_or_else(invalid)?,
        before["modified"]
            .as_str()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    ))
}

pub fn build(
    catalog: &dyn Catalog,
    import: &PreparedImport,
    request: &Request,
    catalog_id: Uuid,
    rig_id: Uuid,
    stopping: impl Fn() -> bool,
) -> Result<Package, Failure> {
    let (manifest, paths, warnings) = manifest(catalog, import, request, &stopping)?;
    let guard = psf_guard_director_interop::collaboration::digest(
        &serde_json::to_vec(&manifest).map_err(|_| invalid())?,
    );
    let mut artifacts = Vec::new();
    let mut names = BTreeSet::new();
    for (kind, path) in paths {
        let (hash, bytes, modified) = hash_with_stop(&path, &stopping)?;
        // Content-addressed names prevent Starfront's same-name/same-size
        // shortcut from confusing different rigs or different file revisions.
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .ok_or_else(invalid)?
            .to_ascii_lowercase();
        let role = if request.output.is_some() {
            "stack"
        } else {
            &kind
        };
        let name = format!("psfg-{role}-{hash}.{extension}");
        if names.insert(name.clone()) {
            artifacts.push(Artifact {
                name,
                kind,
                path,
                bytes,
                modified,
                hash,
            });
        }
    }
    Ok(Package {
        staging_root: catalog.catalog().cache_dir_path.join("transfers"),
        owner: None,
        catalog_id,
        rig_id,
        base_url: import.source().base_url().into(),
        agent_id: import.source().agent_id().into(),
        project: import.share().project_id.clone(),
        label: import
            .share()
            .name
            .clone()
            .unwrap_or_else(|| import.share().project_id.clone()),
        catalog: catalog.catalog().id.clone(),
        manifest,
        guard,
        artifacts,
        warnings,
    })
}
