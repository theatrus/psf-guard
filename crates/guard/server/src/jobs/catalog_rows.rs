//! Rows for the work on one database: refreshes, quality scans, imports,
//! exports, removals and calibration checks.

use psf_guard_calibration::duplicates::DuplicateJobStatus;
use psf_guard_calibration::flat_measure::FlatMeasureStatus;
use psf_guard_calibration::frame_sites::FrameSitesStatus;
use psf_guard_catalog::files::{RefreshProgress, RefreshStage};
use psf_guard_catalog::reject_removal::RemovalJobStatus;
use psf_guard_core::job_line::catalog::PausableJob;
use psf_guard_core::job_text::{grouped, joined, percent, plural};

use super::row::{
    last_part, target_link, waiting_detail, JobRow, LinkView, RowControl, RowKind, RowLink,
    RowStatus,
};
use super::state::{DatabaseState, ProjectOf};

pub(super) fn refresh_stage_label(stage: &RefreshStage) -> &'static str {
    match stage {
        RefreshStage::Idle => "idle",
        RefreshStage::InitializingDirectoryTree => "Scanning folders",
        RefreshStage::LoadingProjects => "Loading projects",
        RefreshStage::ProcessingProjects => "Processing projects",
        RefreshStage::ProcessingTargets => "Processing targets",
        RefreshStage::UpdatingCache => "Updating cache",
        RefreshStage::Completed => "Finishing",
    }
}

pub(super) fn refresh_row(db: &DatabaseState, refresh: &RefreshProgress) -> JobRow {
    let mut detail = match refresh.stage {
        RefreshStage::ProcessingProjects if refresh.projects_total > 0 => format!(
            "{}/{} projects",
            refresh.projects_processed, refresh.projects_total
        ),
        RefreshStage::ProcessingTargets if refresh.targets_total > 0 => format!(
            "{}/{} targets",
            refresh.targets_processed, refresh.targets_total
        ),
        RefreshStage::InitializingDirectoryTree => {
            let mut counts = Vec::new();
            if refresh.directories_processed > 0 {
                counts.push(format!("{} folders", refresh.directories_processed));
            }
            if refresh.files_scanned > 0 {
                counts.push(format!("{} files", refresh.files_scanned));
            }
            let counts = counts.join(", ");
            let place = refresh
                .current_directory_name
                .as_deref()
                .map(last_part)
                .unwrap_or("");
            joined(["Scanning folders", counts.as_str(), place])
        }
        _ => refresh_stage_label(&refresh.stage).to_string(),
    };
    if refresh.files_missing > 0 {
        detail.push_str(&format!(" · {} missing", refresh.files_missing));
    }
    let percent = refresh.get_progress_percentage() as f64;
    // A refresh the cache's expiry or the server's start began is
    // automatic; one a person requested with Refresh is theirs.
    JobRow {
        detail,
        percent: (percent > 0.0).then(|| percent.min(100.0)),
        hint: refresh
            .current_directory_name
            .clone()
            .or_else(|| refresh.current_project_name.clone()),
        link: Some(RowLink::view(LinkView::Grid, &db.id)),
        ..JobRow::new(
            format!("refresh:{}", db.id),
            RowKind::Refresh,
            "Refreshing catalog",
            &db.name,
        )
    }
    .automatic(!refresh.requested)
}

/// A database's quality work: a scan, a database-wide analysis, or both.
/// The analysis scans one target at a time, so its row includes the scan
/// under way. A scan a person started uses the database's scanner, and the
/// analysis waits for it in a row of its own.
pub(super) fn quality_rows(db: &DatabaseState, project_of: ProjectOf) -> Vec<JobRow> {
    let scan = &db.scan;
    let backfill = &db.backfill;
    let verb = if scan.stage == "astrometry" {
        "Solving"
    } else {
        "Scanning"
    };
    // The target the scan is on: its sequence shows the scores it writes.
    let link = if scan.running {
        let mut link = target_link(LinkView::Sequence, &db.id, scan.target_id, None, project_of);
        if link.view == LinkView::Sequence
            && let Some(filter) = &scan.filter_name
        {
            link = link.param("filterName", filter.clone());
        }
        link
    } else {
        target_link(
            LinkView::Sequence,
            &db.id,
            backfill.current_target_id,
            None,
            project_of,
        )
    };
    let frames = if scan.stage == psf_guard_quality::spatial_scan::STAGE_PREPARING {
        "Finding frames to analyze".to_string()
    } else {
        format!("{verb} {}/{} frames", scan.processed, scan.total)
    };
    // An automatic scan paused for a person's work.
    let scan_waits_for = (scan.running && scan.automatic)
        .then(|| scan.waiting_for.clone())
        .flatten();
    let scan_row = |key: String| -> Option<JobRow> {
        scan.running.then(|| {
            JobRow {
                detail: match &scan_waits_for {
                    Some(what) => waiting_detail(Some(what.as_str()), &frames),
                    None => frames.clone(),
                },
                status: if scan_waits_for.is_some() {
                    RowStatus::Waiting
                } else {
                    RowStatus::Running
                },
                waiting_for: scan_waits_for.clone(),
                percent: percent(scan.processed, scan.total),
                hint: scan.current_file.clone(),
                link: Some(link.clone()),
                ..JobRow::new(key, RowKind::Quality, "Analyzing quality", &db.name)
            }
            .automatic(scan.automatic)
        })
    };
    let paused = db.paused.contains(&PausableJob::Quality);
    if !backfill.running && !paused {
        return scan_row(format!("scan:{}", db.id)).into_iter().collect();
    }
    let targets = if backfill.running {
        format!(
            "{}/{} targets",
            backfill.processed_targets, backfill.total_targets
        )
    } else {
        String::new()
    };
    let analysis = JobRow {
        detail: targets.clone(),
        percent: percent(backfill.processed_targets, backfill.total_targets),
        background: true,
        hint: scan.current_file.clone(),
        link: Some(link.clone()),
        ..JobRow::new(
            format!("backfill:{}", db.id),
            RowKind::Quality,
            "Analyzing database quality",
            &db.name,
        )
    }
    .pausable(db, PausableJob::Quality, &targets);
    if paused {
        // A person's scan still runs; an analysis target stops.
        let person = scan_row(format!("scan:{}", db.id)).filter(|_| !scan.automatic);
        return person.into_iter().chain([analysis]).collect();
    }
    if scan.running && !scan.automatic {
        // A person's scan uses the scanner; the analysis waits for it.
        let waiting_for = "a quality scan";
        let person = scan_row(format!("scan:{}", db.id)).expect("the scan runs");
        return vec![
            person,
            JobRow {
                detail: waiting_detail(Some(waiting_for), &targets),
                status: RowStatus::Waiting,
                waiting_for: Some(waiting_for.into()),
                hint: None,
                link: Some(target_link(
                    LinkView::Sequence,
                    &db.id,
                    backfill.current_target_id,
                    None,
                    project_of,
                )),
                ..analysis
            },
        ];
    }
    if !scan.running {
        return vec![analysis];
    }
    let both = format!("{targets} · {frames}");
    vec![JobRow {
        detail: match &scan_waits_for {
            Some(what) => waiting_detail(Some(what.as_str()), &both),
            None => both,
        },
        status: if scan_waits_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: scan_waits_for,
        ..analysis
    }]
}

/// Flat measuring, once a pass has found work. Always automatic: a page
/// that shows the rig raises its priority, but no person started it.
pub(super) fn flats_row(db: &DatabaseState, flats: &FlatMeasureStatus) -> JobRow {
    let mut link = RowLink::view(LinkView::Calibration, &db.id).param("calKind", "flat");
    if let Some(rig) = &flats.rig_uuid {
        link = link.param("calRig", rig.clone());
    }
    let label =
        psf_guard_calibration::flat_measure::label(flats.stage.as_deref(), flats.done, flats.total);
    // A paused pass clears its stage: only a pass at work has a step to
    // show.
    let progress = if flats.active {
        label.clone()
    } else {
        String::new()
    };
    let scope = joined([db.name.as_str(), flats.rig_name.as_deref().unwrap_or("")]);
    JobRow {
        // While it pauses for a person's work it is listed as waiting, as
        // the other automatic jobs are, with the progress it had reached.
        detail: match &flats.waiting_for {
            Some(what) => waiting_detail(Some(what.as_str()), &label),
            None => label,
        },
        status: if flats.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: flats.waiting_for.clone(),
        percent: percent(flats.done, flats.total),
        remaining: psf_guard_calibration::flat_measure::rigs_left(
            flats.rigs_after,
            &flats.next_pass,
        ),
        link: Some(link),
        ..JobRow::new(
            format!("flats:{}", db.id),
            RowKind::Flats,
            "Measuring flats",
            scope,
        )
    }
    .automatic(true)
    .pausable(db, PausableJob::Flats, &progress)
}

/// Reading the sites of calibration frames imported before the catalog
/// stored them, once a pass has frames to read, or while a person has
/// paused it. Automatic.
pub(super) fn sites_row(db: &DatabaseState, sites: &FrameSitesStatus) -> JobRow {
    let label = psf_guard_calibration::frame_sites::label(sites.done, sites.total);
    // The pass a pause ended, if it had frames left.
    let progress = if sites.done < sites.total {
        label.clone()
    } else {
        String::new()
    };
    JobRow {
        detail: match &sites.waiting_for {
            Some(what) => waiting_detail(Some(what.as_str()), &label),
            None => label,
        },
        status: if sites.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: sites.waiting_for.clone(),
        percent: percent(sites.done, sites.total),
        remaining: sites.next_pass.then(|| "another pass queued".to_string()),
        link: Some(RowLink::view(LinkView::Calibration, &db.id)),
        ..JobRow::new(
            format!("sites:{}", db.id),
            RowKind::Sites,
            "Reading frame sites",
            &db.name,
        )
    }
    .automatic(true)
    .pausable(db, PausableJob::Sites, &progress)
}

/// Calibration grading, once a pass has frames to measure: always
/// automatic. A pass that only regrades the library is quick, and gets no
/// row. While it waits for a person's work, the row shows what for.
pub(super) fn grading_row(db: &DatabaseState, interactive: Option<&str>) -> JobRow {
    let grading = &db.grading;
    let waiting = grading.stage.as_deref() == Some("waiting");
    let label = match grading.stage.as_deref() {
        Some("grading") => "Grading the library".to_string(),
        _ => format!(
            "Measuring {} of {} {}",
            grouped(grading.done.min(grading.to_measure)),
            grouped(grading.to_measure),
            plural(grading.to_measure, "frame", "frames")
        ),
    };
    let waiting_for = waiting.then(|| interactive.map(str::to_string)).flatten();
    JobRow {
        detail: if waiting {
            waiting_detail(waiting_for.as_deref(), &label)
        } else {
            label
        },
        status: if waiting {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for,
        percent: percent(grading.done, grading.to_measure),
        link: Some(RowLink::view(LinkView::Calibration, &db.id)),
        ..JobRow::new(
            format!("grading:{}", db.id),
            RowKind::Grading,
            "Grading calibration frames",
            &db.name,
        )
    }
    .automatic(true)
}

/// An import that writes. A scheduled one is automatic work.
pub(super) fn import_row(
    db: &DatabaseState,
    import: &psf_guard_catalog::import_job::ImportJobProgress,
) -> JobRow {
    let automatic = import.trigger == "automatic";
    let detail = match import.stage.as_str() {
        "importing" => "Writing frames to the catalog".to_string(),
        _ => format!(
            "{} of {} {} read",
            grouped(import.scanned_files.min(import.total_files)),
            grouped(import.total_files),
            plural(import.total_files, "header", "headers")
        ),
    };
    JobRow {
        detail,
        percent: (import.stage == "scanning")
            .then(|| percent(import.scanned_files, import.total_files))
            .flatten(),
        background: automatic,
        automatic,
        control: Some(RowControl::Import {
            db_id: db.id.clone(),
        }),
        stoppable: true,
        ..JobRow::new(
            format!("import:{}", db.id),
            RowKind::Import,
            if automatic {
                "Importing new frames"
            } else {
                "Importing frames"
            },
            &db.name,
        )
    }
}

/// An export into the database's export folder.
pub(super) fn export_row(
    db: &DatabaseState,
    export: &psf_guard_catalog::export_job::ExportJobProgress,
) -> JobRow {
    let detail = match export.stage.as_str() {
        "placing" => format!(
            "{} of {} {} placed",
            grouped(export.placed_files.min(export.total_files)),
            grouped(export.total_files),
            plural(export.total_files, "file", "files")
        ),
        "scripts" => "Writing the WBPP runner".to_string(),
        _ => "Planning the export".to_string(),
    };
    JobRow {
        detail,
        percent: (export.stage == "placing")
            .then(|| percent(export.placed_files, export.total_files))
            .flatten(),
        hint: Some(export.destination.clone()),
        control: Some(RowControl::Export {
            db_id: db.id.clone(),
        }),
        stoppable: true,
        ..JobRow::new(
            format!("export:{}", db.id),
            RowKind::Export,
            if export.scope.is_empty() {
                "Exporting frames".to_string()
            } else {
                format!("Exporting {}", export.scope)
            },
            &db.name,
        )
    }
}

/// Preview pre-generation, once a pass has previews to write: always
/// automatic. A pass that finds every preview written gets no row. While it
/// waits for a person's work, the row shows what for. Frames whose file is
/// not below the image folders are counted after the progress.
pub(super) fn pregeneration_row(db: &DatabaseState) -> JobRow {
    let pass = &db.pregeneration;
    let mut label = psf_guard_catalog::preview_pregeneration::label(pass.done, pass.total);
    if pass.missing > 0 {
        use psf_guard_core::job_text::{grouped, plural};
        label.push_str(&format!(
            " · {} {} not found",
            grouped(pass.missing),
            plural(pass.missing, "file", "files")
        ));
    }
    // The pass a pause ended, if it had images left.
    let progress = if pass.done < pass.total {
        label.clone()
    } else {
        String::new()
    };
    JobRow {
        detail: match &pass.waiting_for {
            Some(what) => waiting_detail(Some(what.as_str()), &label),
            None => label,
        },
        status: if pass.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: pass.waiting_for.clone(),
        percent: percent(pass.done, pass.total),
        ..JobRow::new(
            format!("pregeneration:{}", db.id),
            RowKind::Pregeneration,
            "Generating previews",
            &db.name,
        )
    }
    .automatic(true)
    .pausable(db, PausableJob::Pregeneration, &progress)
}

/// The catalog's upkeep while it runs: building PSF Guard's query indexes,
/// reading the readout modes of calibration frames that lack them, or
/// pairing calibrated copies with their lights. Always automatic. Reading
/// readout modes gets a row only once it has frames to read.
pub(super) fn upkeep_row(db: &DatabaseState) -> Option<JobRow> {
    use psf_guard_catalog::catalog_upkeep::UpkeepStage;
    let upkeep = &db.upkeep;
    let (title, detail) = match upkeep.stage {
        UpkeepStage::Idle => return None,
        UpkeepStage::BuildingIndexes => ("Building query indexes", String::new()),
        UpkeepStage::ReadingReadoutModes if upkeep.total == 0 => return None,
        UpkeepStage::ReadingReadoutModes => (
            "Reading readout modes",
            format!(
                "{} of {} calibration {}",
                grouped(upkeep.done.min(upkeep.total)),
                grouped(upkeep.total),
                plural(upkeep.total, "frame", "frames")
            ),
        ),
        UpkeepStage::PairingCopies => ("Pairing calibrated copies", String::new()),
    };
    Some(
        JobRow {
            detail,
            status: RowStatus::Running,
            percent: percent(upkeep.done, upkeep.total),
            link: Some(RowLink::view(LinkView::Calibration, &db.id)),
            ..JobRow::new(
                format!("upkeep:{}", db.id),
                RowKind::Upkeep,
                title,
                &db.name,
            )
        }
        .automatic(true),
    )
}

/// Working out calibration health, once a pass has projects to judge:
/// always automatic.
pub(super) fn health_row(db: &DatabaseState) -> JobRow {
    let health = &db.health;
    JobRow {
        detail: format!(
            "{} of {} {}",
            grouped(health.judged.min(health.total)),
            grouped(health.total),
            plural(health.total, "project", "projects")
        ),
        percent: percent(health.judged, health.total),
        link: Some(RowLink::view(LinkView::Calibration, &db.id)),
        ..JobRow::new(
            format!("health:{}", db.id),
            RowKind::Health,
            "Checking calibration health",
            &db.name,
        )
    }
    .automatic(true)
}

/// The Calibration page reading light headers the health pass has not kept:
/// a view asked for them, so they are a person's work.
pub(super) fn headers_row(db: &DatabaseState, (read, total): (usize, usize)) -> JobRow {
    JobRow {
        detail: format!(
            "{} of {} {}",
            grouped(read.min(total)),
            grouped(total),
            plural(total, "header", "headers")
        ),
        percent: percent(read, total),
        link: Some(RowLink::view(LinkView::Calibration, &db.id)),
        ..JobRow::new(
            format!("headers:{}", db.id),
            RowKind::Headers,
            "Reading light headers",
            &db.name,
        )
    }
}

/// Working out what the flat groups feed, for the Calibration page and the
/// Images filter: background work.
pub(super) fn flat_use_row(db: &DatabaseState) -> JobRow {
    JobRow {
        detail: "Matching lights to flat groups".into(),
        link: Some(RowLink::view(LinkView::Calibration, &db.id)),
        ..JobRow::new(
            format!("flat-use:{}", db.id),
            RowKind::FlatUse,
            "Working out what the flat groups feed",
            &db.name,
        )
    }
    .automatic(true)
}

/// The duplicate check or repair: a person's, or the check a page starts on
/// its own, which runs as background work and is listed as waiting while it
/// pauses for a person's work.
pub(super) fn duplicates_row(db: &DatabaseState, duplicates: &DuplicateJobStatus) -> JobRow {
    let label = psf_guard_calibration::duplicates::label(
        duplicates.stage.as_deref(),
        duplicates.done,
        duplicates.total,
    );
    let background = duplicates.priority.as_deref() == Some("background");
    let title = psf_guard_calibration::duplicates::title(duplicates.action.as_deref());
    JobRow {
        detail: match &duplicates.waiting_for {
            Some(what) => waiting_detail(Some(what.as_str()), &label),
            None => label,
        },
        status: if duplicates.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: duplicates.waiting_for.clone(),
        percent: percent(duplicates.done, duplicates.total),
        stoppable: true,
        control: Some(RowControl::Duplicates {
            db_id: db.id.clone(),
        }),
        link: Some(RowLink::view(LinkView::Calibration, &db.id).param("calDupes", "true")),
        ..JobRow::new(
            format!("duplicates:{}", db.id),
            RowKind::Duplicates,
            title,
            &db.name,
        )
    }
    .automatic(background)
}

/// Purge Rejects' preview, removal, restore or trash emptying. A person
/// starts each from Settings › Databases, which is a dialog, so the row has
/// no link.
pub(super) fn rejects_row(db: &DatabaseState, rejects: &RemovalJobStatus) -> JobRow {
    use psf_guard_catalog::reject_removal as removal_job;
    let title = removal_job::title(rejects.action.as_deref());
    JobRow {
        detail: removal_job::label(rejects.stage.as_deref(), rejects.done, rejects.total),
        percent: percent(rejects.done, rejects.total),
        stoppable: true,
        control: Some(RowControl::Rejects {
            db_id: db.id.clone(),
        }),
        ..JobRow::new(
            format!("rejects:{}", db.id),
            RowKind::Rejects,
            title,
            &db.name,
        )
    }
}

/// Fix target positions' check or move. A person starts each from
/// Settings › Databases, so the row has no link.
pub(super) fn target_positions_row(
    db: &DatabaseState,
    positions: &psf_guard_catalog::target_positions::TargetPositionsStatus,
) -> JobRow {
    use psf_guard_catalog::target_positions as positions_job;
    let action = positions.action.as_deref();
    JobRow {
        detail: positions_job::label(action, positions.done, positions.total),
        percent: percent(positions.done, positions.total),
        stoppable: true,
        control: Some(RowControl::TargetPositions {
            db_id: db.id.clone(),
        }),
        ..JobRow::new(
            format!("target-positions:{}", db.id),
            RowKind::TargetPositions,
            positions_job::title(action),
            &db.name,
        )
    }
}
