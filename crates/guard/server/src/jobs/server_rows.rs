//! Rows for transfers, syncs, backups, previews and the installs a person
//! starts for the whole server.

use std::collections::HashMap;

use psf_guard_backup::job::{JobStatus as BackupJob, Location};
use psf_guard_core::job_text::percent;
use psf_guard_installs::catalog_install::{CatalogInstallPreset, CatalogInstallProgress};
use psf_stacking::ids::DatabaseId;
use serde_json::Value;

use super::row::{JobRow, LinkView, RowControl, RowKind, RowLink, RowStatus};
use super::state::TsSyncJob;
use crate::previews::{PreviewKind, PreviewRun};

/// A collaboration transfer: a person's, or one the connection's policy
/// queued. A transfer held for a person's review, before upload or after a
/// failed upload, needs attention; a paused transfer, or one waiting for
/// its retry, is listed as waiting. Returns `None` for a finished transfer.
pub(super) fn transfer_row(job: &Value) -> Option<JobRow> {
    let text = |field: &str| job[field].as_str().unwrap_or("").to_string();
    let number = |field: &str| job[field].as_u64().unwrap_or(0);
    let state = text("state");
    if matches!(state.as_str(), "complete" | "cancelled") {
        return None;
    }
    let active = matches!(state.as_str(), "uploading" | "preparing");
    let sent = number("completed_bytes") + number("sent_bytes");
    let total_bytes = number("total_bytes");
    let state_label = match state.as_str() {
        "preparing" => "Checking files",
        "review" => "Review required",
        "queued" => "Pending",
        "uploading" => "Uploading",
        "paused" => "Paused",
        "retry" => "Retry scheduled",
        "needs_review" => "Needs attention",
        _ => "",
    };
    let current_file = text("current_file");
    let automatic = job["automatic"].as_bool().unwrap_or(false);
    Some(
        JobRow {
            detail: job["error"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "{}/{} files · {:.1} MiB",
                        number("completed_files"),
                        number("total_files"),
                        sent as f64 / 1024.0 / 1024.0
                    )
                }),
            status: if active {
                RowStatus::Running
            } else if matches!(state.as_str(), "review" | "needs_review") {
                RowStatus::Attention
            } else if state == "queued" {
                RowStatus::Queued
            } else {
                RowStatus::Waiting
            },
            state_label: (!state_label.is_empty()).then(|| state_label.to_string()),
            percent: (active && total_bytes > 0)
                .then(|| (100.0 * sent as f64 / total_bytes as f64).min(100.0)),
            hint: (!current_file.is_empty()).then_some(current_file),
            transfer: Some(job.clone()),
            ..JobRow::new(
                format!("transfer:{}", text("id")),
                RowKind::Transfer,
                "Transfers",
                format!("{} · {}", text("catalog"), text("label")),
            )
        }
        .automatic(automatic),
    )
}

/// A Target Scheduler sync or import that runs, or that failed. Returns
/// `None` for one that finished without an error.
pub(super) fn ts_sync_row(job: &TsSyncJob) -> Option<JobRow> {
    if !job.running && job.error.is_none() {
        return None;
    }
    let title = if job.id.starts_with("import:") {
        if job.source_connected {
            "Importing Target Scheduler"
        } else {
            "Importing catalog copy"
        }
    } else {
        "Target Scheduler sync"
    };
    let detail = match (&job.error, job.stage.as_str()) {
        (Some(error), _) if !error.is_empty() => error.clone(),
        (_, "copying") => "Copying a consistent database snapshot".into(),
        (_, "initializing") => "Preparing the working catalog".into(),
        _ => "Importing captures and syncing grades".into(),
    };
    Some(
        JobRow {
            detail,
            status: if job.error.is_some() {
                RowStatus::Attention
            } else if job.waiting_for.is_some() {
                RowStatus::Waiting
            } else {
                RowStatus::Running
            },
            waiting_for: job.waiting_for.clone(),
            control: job.running.then(|| RowControl::TsSync {
                job_id: job.id.clone(),
            }),
            stoppable: job.running && !job.stopping,
            percent: (job.stage == "copying" && job.pages_total > 0)
                .then(|| (100.0 * job.pages_done as f64 / job.pages_total as f64).round()),
            ..JobRow::new(
                format!("ts-sync:{}", job.id),
                RowKind::Transfer,
                title,
                &job.name,
            )
        }
        .automatic(job.automatic),
    )
}

/// A fused project being fused, or waiting for another one.
pub(super) fn fusion_row(
    id: psf_guard_fusion::model::FusedProjectId,
    name: &str,
    job: &psf_guard_fusion::view::FusionJob,
) -> JobRow {
    JobRow {
        detail: job.doing.clone(),
        status: if job.queued {
            RowStatus::Queued
        } else if job.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: job.waiting_for.clone(),
        control: Some(RowControl::Fusion { project_id: id }),
        stoppable: !job.stopping,
        link: Some(RowLink::fused(id)),
        ..JobRow::new(
            format!("fusion:{id}"),
            RowKind::Fusion,
            "Fusing stacks",
            name,
        )
    }
    .automatic(job.automatic)
}

/// A finished picture being read or placed on the sky, or waiting for
/// another one.
pub(super) fn finished_picture_row(
    picture: &psf_guard_finished_pictures::view::FinishedPictureView,
) -> Option<JobRow> {
    let job = picture.job.as_ref()?;
    let link = if picture.catalog.as_str() == psf_guard_core::slug::FUSION {
        picture.project.parse().ok().map(RowLink::fused)
    } else {
        Some(RowLink {
            project: Some(picture.project_id),
            ..RowLink::view(LinkView::Stacks, &picture.catalog)
        })
    };
    Some(JobRow {
        detail: job.doing.clone(),
        status: if job.queued {
            RowStatus::Queued
        } else {
            RowStatus::Running
        },
        control: Some(RowControl::FinishedPicture {
            picture_id: picture.id,
        }),
        stoppable: !job.stopping,
        link,
        ..JobRow::new(
            format!("finished-picture:{}", picture.id),
            RowKind::FinishedPicture,
            "Placing a finished picture",
            &picture.name,
        )
    })
}

/// A backup: a person's from Settings, or the schedule's, which pauses for
/// a person's work and is listed as waiting meanwhile. Settings is a
/// dialog, not a view, so the row has no link.
pub(super) fn backup_row(job: &BackupJob) -> JobRow {
    let scheduled = job.trigger == psf_guard_backup::Trigger::Schedule;
    JobRow {
        detail: job.description(),
        status: if job.waiting_for.is_some() {
            RowStatus::Waiting
        } else {
            RowStatus::Running
        },
        waiting_for: job.waiting_for.clone(),
        percent: job.percent(),
        stoppable: !job.stopping,
        control: Some(RowControl::Backup),
        hint: Some(if job.location == Location::Downloads {
            "For download".into()
        } else {
            job.destination.clone()
        }),
        ..JobRow::new(
            format!("backup:{}", job.started_at),
            RowKind::Backup,
            if scheduled {
                "Scheduled backup"
            } else {
                "Backing up"
            },
            if job.scope == psf_guard_core::backup_settings::BackupScope::Full {
                "Settings and catalogs"
            } else {
                "Settings"
            },
        )
    }
    .automatic(scheduled)
}

/// A preview: one a person waits for, or one the server started on its
/// own. It runs at once and Stop ends it.
pub(super) fn preview_row(run: &PreviewRun, names: &HashMap<&str, &str>) -> JobRow {
    JobRow {
        control: Some(RowControl::Preview {
            preview: run.kind,
            key: run.key.clone(),
        }),
        stoppable: true,
        started_at: Some(run.started_at),
        background: !run.attended,
        automatic: !run.attended,
        ..JobRow::new(
            format!("preview:{:?}:{}", run.kind, run.key),
            RowKind::Preview,
            run.label.clone(),
            match run.kind {
                PreviewKind::NightPlans => "Rigs",
                _ => names.get(run.db_id.as_str()).copied().unwrap_or(&run.db_id),
            },
        )
    }
}

/// A Seiza catalog installation a person started in Settings › Catalogs.
/// Settings is a dialog, not a view, so the row has no link.
pub(super) fn catalog_install_row(progress: &CatalogInstallProgress) -> JobRow {
    let percent = match progress.bytes_total {
        Some(total) if total > 0 => {
            Some((100.0 * progress.bytes_completed.unwrap_or(0) as f64 / total as f64).min(100.0))
        }
        _ => (progress.files_total > 0).then(|| {
            (100.0 * progress.files_completed as f64 / progress.files_total as f64).min(100.0)
        }),
    };
    JobRow {
        detail: progress.message.clone(),
        percent,
        hint: progress.output_dir.clone(),
        control: Some(RowControl::CatalogInstall),
        stoppable: true,
        ..JobRow::new(
            format!("catalog:{}", progress.started_at.unwrap_or(0)),
            RowKind::Catalog,
            match progress.preset {
                Some(CatalogInstallPreset::GaiaPhotometry) => "Installing Gaia colors",
                Some(CatalogInstallPreset::GaiaSpectra) => "Installing Gaia spectra",
                Some(CatalogInstallPreset::GaiaDr4) => "Installing Gaia DR4",
                _ => "Installing catalogs",
            },
            "Seiza catalogs",
        )
    }
}

/// An RC-Astro license check a person started in Settings. The row gives
/// the computer checked and nothing of the result, which holds the
/// RC-Astro account's address. Settings is a dialog, so the row has no
/// link.
pub(super) fn license_check_row(
    check: &psf_guard_workers::workers::license::RunningCheck,
) -> JobRow {
    JobRow {
        detail: format!("Asking RC-Astro about {}", check.computer),
        control: Some(RowControl::LicenseCheck {
            key: check.key.clone(),
        }),
        stoppable: true,
        ..JobRow::new(
            format!("rc-astro-license:{}:{}", check.key, check.started_at),
            RowKind::Catalog,
            "Checking the RC-Astro license",
            "RC-Astro",
        )
    }
}

/// A download of ONNX Runtime, the noise model or the sharpen model a
/// person started in Settings › Processing › Processing tools. Settings is
/// a dialog, not a view, so the row has no link.
pub(super) fn noise_model_download_row(
    progress: &psf_guard_workers::seiza_install::DownloadProgress,
) -> JobRow {
    use psf_guard_workers::seiza_install::DownloadPart;
    let (title, subject) = match progress.part {
        Some(DownloadPart::Runtime) => ("Downloading ONNX Runtime", "Noise model"),
        Some(DownloadPart::SharpenModel) => ("Downloading the sharpen model", "Sharpen model"),
        _ => ("Downloading the noise model", "Noise model"),
    };
    JobRow {
        detail: progress.message.clone(),
        percent: match progress.bytes_total {
            Some(total) if total > 0 => Some(
                (100.0 * progress.bytes_completed.unwrap_or(0) as f64 / total as f64).min(100.0),
            ),
            _ => None,
        },
        control: Some(RowControl::NoiseModelDownload),
        stoppable: true,
        ..JobRow::new(
            format!("noise-model:{}", progress.started_at.unwrap_or(0)),
            RowKind::Catalog,
            title,
            subject,
        )
    }
}

/// An offline sky map being installed from Settings › Offline sky maps.
/// Settings is a dialog, not a view, so the row has no link.
pub(super) fn sky_map_install_row(
    progress: &psf_guard_installs::sky_map_admin::InstallProgress,
) -> JobRow {
    let set = progress
        .set
        .as_deref()
        .and_then(psf_guard_core::sky_map_install::set)
        .map(|set| set.name)
        .unwrap_or("Offline sky map");
    JobRow {
        detail: progress.message.clone(),
        percent: match progress.bytes_total {
            Some(total) if total > 0 => Some(
                (100.0 * progress.bytes_completed.unwrap_or(0) as f64 / total as f64).min(100.0),
            ),
            _ => None,
        },
        control: Some(RowControl::SkyMapInstall),
        stoppable: true,
        ..JobRow::new(
            format!("sky-map:{}", progress.started_at.unwrap_or(0)),
            RowKind::Catalog,
            "Installing an offline sky map",
            set,
        )
    }
}

/// A move of a database's PSF Studio files to the folder Settings chose.
/// Stop ends it after the file being copied; Settings › Databases can then
/// finish or undo it.
pub(super) fn studio_move_row(
    db_id: &DatabaseId,
    db_name: &str,
    running: &psf_guard_studio_pictures::home_moves::RunningMove,
) -> JobRow {
    use psf_guard_studio_pictures::home_moves::MoveStage;
    let copying = running.stage == MoveStage::Copying;
    let megabytes = |bytes: u64| bytes.div_ceil(1024 * 1024);
    JobRow {
        detail: if running.stop_requested && copying {
            "Stopping after this file".to_string()
        } else if copying {
            format!(
                "{}/{} files \u{00b7} {} of {} MB",
                running.progress.done_files,
                running.progress.total_files,
                megabytes(running.progress.done_bytes),
                megabytes(running.progress.total_bytes)
            )
        } else {
            "Removing the old copies".to_string()
        },
        percent: if copying {
            percent(
                running.progress.done_bytes as usize,
                running.progress.total_bytes as usize,
            )
        } else {
            None
        },
        hint: Some(format!(
            "{} \u{2192} {}",
            running.from.display(),
            running.to.display()
        )),
        stoppable: copying,
        control: Some(RowControl::StudioHome {
            db_id: db_id.clone(),
        }),
        ..JobRow::new(
            format!("studio-home:{db_id}"),
            RowKind::StudioFiles,
            "Moving PSF Studio files",
            db_name,
        )
    }
}
