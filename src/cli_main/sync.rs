//! The `psf-guard sync` commands.

use super::*;
use crate::cli::{SyncGradesArgs, SyncKind, SyncPlanningArgs, SyncPullArgs, SyncRemoteArgs};

/// Runs `psf-guard sync`.
pub(super) fn run_sync(kind: SyncKind) -> Result<()> {
    match kind {
        SyncKind::Remote(args) => run_sync_remote(args),
        SyncKind::Grades(args) => run_sync_grades(args),
        SyncKind::Pull(args) => run_sync_pull(args),
        SyncKind::Planning(args) => run_sync_planning(args),
    }
}

/// Runs `psf-guard sync remote`.
fn run_sync_remote(args: SyncRemoteArgs) -> Result<()> {
    let SyncRemoteArgs {
        direction,
        local,
        peer,
        token,
        token_file,
        peer_catalog,
        dry_run,
        all_grades,
        no_image_data,
        registry,
    } = args;
    use crate::server::sync_client::{
        print_remote_summary, sync_remote, RemoteDirection, RemoteSyncOptions,
    };
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_frames::commands::sync::resolve_db_path;

    let direction = match direction.as_str() {
        "pull" => RemoteDirection::Pull,
        "push-planning" => RemoteDirection::PushPlanning,
        "push-grades" => RemoteDirection::PushGrades,
        other => return Err(anyhow::anyhow!("unknown direction {other}")),
    };
    let peer_token = read_peer_token(token.as_deref(), token_file.as_deref())?;
    let reg = if Path::new(&local).is_file() {
        None
    } else {
        let registry_path = match &registry {
            Some(path) => PathBuf::from(path),
            None => DbRegistry::default_path().context("resolving default registry path")?,
        };
        Some(
            DbRegistry::load_or_init(&registry_path)
                .with_context(|| format!("loading registry at {}", registry_path.display()))?,
        )
    };
    let local_path = resolve_db_path(reg.as_ref(), &local)?;
    // How the local catalog names itself in a bundle it sends. The
    // slug when there is one, so the peer's audit log records
    // something the operator recognises.
    let local_id = reg
        .as_ref()
        .and_then(|registry| registry.find(&local))
        .map(|entry| entry.id.clone())
        .unwrap_or_else(|| {
            local_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "local".to_string())
        });

    let runtime = tokio::runtime::Runtime::new()?;
    let outcome = runtime.block_on(sync_remote(RemoteSyncOptions {
        direction,
        local_path,
        local_id,
        peer_url: peer,
        peer_token,
        peer_catalog,
        reviewed_only: !all_grades,
        dry_run,
        with_image_data: !no_image_data,
        stop: psf_stacking::concurrency::Stop::new(),
        // A terminal run applies what it reads; it has no
        // preview to hold it to.
        deletions: Default::default(),
    }))?;
    print_remote_summary(&outcome.summary);
    println!(
        "{} with {} ({})",
        if outcome.applied {
            "Applied"
        } else {
            "Dry run — nothing written"
        },
        outcome.peer_catalog,
        outcome.peer_product
    );
    Ok(())
}

/// Runs `psf-guard sync grades`.
fn run_sync_grades(args: SyncGradesArgs) -> Result<()> {
    let SyncGradesArgs {
        from,
        to,
        dry_run,
        status,
        project,
        target,
        registry,
        verbose,
    } = args;
    use psf_guard_frames::commands::sync::{parse_status, sync_grades, SyncGradesOptions};

    let status_filter = match status.as_deref() {
        Some(s) => Some(parse_status(s)?),
        None => None,
    };

    let pair = open_sync_pair(&from, &to, registry.as_deref())?;

    let options = SyncGradesOptions {
        status_filter,
        reviewed_only: false,
        project_filter: project,
        target_filter: target,
        dry_run,
    };

    let summary = sync_grades(&pair.source, &pair.destination, &options)?;

    if verbose && !summary.changes.is_empty() {
        use psf_stacking::models::GradingStatus;
        println!("Grade transitions (dest → src):");
        for c in &summary.changes {
            println!(
                "  {}  {} → {}{}",
                c.guid,
                GradingStatus::from_i32(c.from),
                GradingStatus::from_i32(c.to),
                c.reason
                    .as_deref()
                    .map(|r| format!("  [{}]", r))
                    .unwrap_or_default(),
            );
        }
    }

    println!(
        "\nGrade sync {} {} → {}:",
        if dry_run { "(dry-run)" } else { "(live)" },
        pair.from_path.display(),
        pair.to_path.display(),
    );
    println!(
        "  source rows considered: {} (skipped, no guid: {})",
        summary.source_considered, summary.source_no_guid
    );
    println!("  matched in destination: {}", summary.matched);
    println!(
        "    changed:   {}{}",
        summary.changed,
        if dry_run { " (would change)" } else { "" }
    );
    println!("    unchanged: {}", summary.unchanged);
    println!(
        "  source guid not in destination: {}",
        summary.unmatched_source
    );
    println!("  destination guid not in source: {}", summary.dest_only);
    if summary.duplicate_guids > 0 {
        println!("  duplicate guids skipped: {}", summary.duplicate_guids);
    }
    if !summary.transitions.is_empty() {
        println!("  transitions:");
        for (label, count) in &summary.transitions {
            println!("    {}: {}", label, count);
        }
    }
    Ok(())
}

/// Runs `psf-guard sync pull`.
fn run_sync_pull(args: SyncPullArgs) -> Result<()> {
    let SyncPullArgs {
        from,
        to,
        dry_run,
        no_image_data,
        project,
        registry,
        verbose,
    } = args;
    use psf_guard_frames::commands::sync::{sync_pull, PullOptions, TableCounts};
    let pair = open_sync_pair(&from, &to, registry.as_deref())?;

    let options = PullOptions {
        dry_run,
        with_image_data: !no_image_data,
        project_filter: project,
        deletions: Default::default(),
    };

    let summary = sync_pull(&pair.source, &pair.destination, &options)?;

    if verbose && !summary.changes.is_empty() {
        println!("Entity changes:");
        for c in &summary.changes {
            println!("  {}", c);
        }
    }

    let tc = |label: &str, c: &TableCounts| {
        let skipped = if c.skipped > 0 {
            format!(" skipped={}", c.skipped)
        } else {
            String::new()
        };
        let deleted = if c.deleted > 0 {
            format!(" deleted={}", c.deleted)
        } else {
            String::new()
        };
        println!(
            "  {:<16} inserted={} updated={} unchanged={}{}{}",
            label, c.inserted, c.updated, c.unchanged, skipped, deleted
        );
    };
    println!(
        "\nEntity pull {} {} → {}:",
        if dry_run { "(dry-run)" } else { "(live)" },
        pair.from_path.display(),
        pair.to_path.display(),
    );
    tc("exposuretemplate", &summary.exposuretemplate);
    tc("project", &summary.project);
    tc("ruleweight", &summary.ruleweight);
    tc("target", &summary.target);
    tc("exposureplan", &summary.exposureplan);
    tc("acquiredimage", &summary.acquiredimage);
    println!(
        "    grades: filled(pending→telescope)={} preserved(local)={} adopted(local rows)={}",
        summary.grade_filled, summary.grade_preserved, summary.adopted
    );
    if summary.imagedata_synced {
        tc("imagedata", &summary.imagedata);
    } else {
        println!("  imagedata        skipped (--no-image-data)");
    }
    tc("calibration rigs", &summary.calibration_rigs);
    tc("rig bindings", &summary.calibration_rig_bindings);
    tc("calibration FITS", &summary.calibration_frames);
    tc("calibration grades", &summary.calibration_grades);
    if let Some(line) =
        psf_guard_frames::commands::sync::calibration_choice_line(&summary.calibration_choices)
    {
        println!("    {line}");
    }
    tc("calibrated copies", &summary.frame_derivatives);

    // Human-readable byte size.
    let human = |n: u64| -> String {
        const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
        let mut f = n as f64;
        let mut i = 0;
        while f >= 1024.0 && i < UNITS.len() - 1 {
            f /= 1024.0;
            i += 1;
        }
        if i == 0 {
            format!("{} {}", n, UNITS[0])
        } else {
            format!("{:.1} {}", f, UNITS[i])
        }
    };
    let suffix = if dry_run { " (planned)" } else { "" };
    println!(
        "  ── total: inserted={} updated={}{}",
        summary.total_inserted(),
        summary.total_updated(),
        suffix
    );
    if summary.imagedata_synced {
        println!(
            "     imagedata copied: {}{}",
            human(summary.imagedata_bytes),
            suffix
        );
    }
    Ok(())
}

/// Runs `psf-guard sync planning`.
fn run_sync_planning(args: SyncPlanningArgs) -> Result<()> {
    let SyncPlanningArgs {
        from,
        to,
        dry_run,
        project,
        registry,
        verbose,
    } = args;
    use psf_guard_frames::commands::sync::{sync_planning, PlanningOptions, TableCounts};

    let pair = open_sync_pair(&from, &to, registry.as_deref())?;
    let summary = sync_planning(
        &pair.source,
        &pair.destination,
        &PlanningOptions {
            dry_run,
            project_filter: project,
            // `--to` names a Target Scheduler file: a project the
            // source deleted only loses its rows there.
            destination: psf_guard_frames::commands::sync::SyncDestination::Scheduler,
            deletions: Default::default(),
        },
    )?;

    if verbose {
        for change in &summary.changes {
            println!("  {}", change);
        }
    }
    let print_counts = |label: &str, counts: &TableCounts| {
        let deleted = if counts.deleted > 0 {
            format!(" deleted={}", counts.deleted)
        } else {
            String::new()
        };
        println!(
            "  {:<16} inserted={} updated={} unchanged={} skipped={}{}",
            label, counts.inserted, counts.updated, counts.unchanged, counts.skipped, deleted
        );
    };
    println!(
        "\nPlanning sync {} {} → {}:",
        if dry_run { "(dry-run)" } else { "(live)" },
        pair.from_path.display(),
        pair.to_path.display(),
    );
    print_counts("exposuretemplate", &summary.exposuretemplate);
    print_counts("project", &summary.project);
    print_counts("ruleweight", &summary.ruleweight);
    print_counts("target", &summary.target);
    print_counts("exposureplan", &summary.exposureplan);
    println!(
        "  ── total: inserted={} updated={}{}",
        summary.total_inserted(),
        summary.total_updated(),
        if dry_run { " (planned)" } else { "" }
    );
    println!("     telescope capture counts, images, and grades were left unchanged");
    Ok(())
}

pub(super) struct SyncPair {
    pub(super) from_path: PathBuf,
    pub(super) to_path: PathBuf,
    pub(super) source: Connection,
    pub(super) destination: Connection,
}

/// Resolve registry slugs or file paths, reject self-sync, and open one
/// read-only source plus one existing read-write destination.
pub(super) fn open_sync_pair(from: &str, to: &str, registry: Option<&str>) -> Result<SyncPair> {
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_frames::commands::sync::resolve_db_path;

    let need_registry = !Path::new(from).is_file() || !Path::new(to).is_file();
    let registry_obj = if need_registry {
        let registry_path = match registry {
            Some(path) => PathBuf::from(path),
            None => DbRegistry::default_path().context("resolving default registry path")?,
        };
        Some(
            DbRegistry::load_or_init(&registry_path)
                .with_context(|| format!("loading registry at {}", registry_path.display()))?,
        )
    } else {
        None
    };

    let from_path = resolve_db_path(registry_obj.as_ref(), from)?;
    let to_path = resolve_db_path(registry_obj.as_ref(), to)?;
    let from_canon = std::fs::canonicalize(&from_path).unwrap_or_else(|_| from_path.clone());
    let to_canon = std::fs::canonicalize(&to_path).unwrap_or_else(|_| to_path.clone());
    if from_canon == to_canon {
        return Err(anyhow::anyhow!(
            "Source and destination resolve to the same database ({}); nothing to sync",
            from_canon.display()
        ));
    }

    let source = Connection::open_with_flags(&from_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening source database {}", from_path.display()))?;
    let destination = Connection::open_with_flags(&to_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| format!("opening destination database {}", to_path.display()))?;
    // Upgrade (and back up) the destination before the sync transaction, where
    // a mid-transaction upgrade could not take a backup first.
    psf_stacking::calibration::migrate_existing(&destination)
        .with_context(|| format!("upgrading PSF Guard tables in {}", to_path.display()))?;

    Ok(SyncPair {
        from_path,
        to_path,
        source,
        destination,
    })
}

/// Resolve the peer key from a file, an argument, or the environment.
fn read_peer_token(token: Option<&str>, token_file: Option<&str>) -> Result<String> {
    if let Some(path) = token_file {
        let contents = std::fs::read_to_string(path)
            .with_context(|| format!("reading the peer token from {path}"))?;
        return Ok(contents.trim().to_string());
    }
    if let Ok(value) = std::env::var("PSF_GUARD_SYNC_TOKEN")
        && !value.trim().is_empty()
    {
        return Ok(value.trim().to_string());
    }
    match token {
        Some(token) if !token.trim().is_empty() => Ok(token.trim().to_string()),
        _ => Err(anyhow::anyhow!(
            "no peer key: pass --token-file, set PSF_GUARD_SYNC_TOKEN, or pass --token"
        )),
    }
}
