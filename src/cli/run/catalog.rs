//! Commands that build, import into, export from and repair a catalog, and
//! list and regrade its frames.

use super::rejects::{planned_project_guids, removal_entry, reported_image_guids};
use super::*;
use crate::cli::args::{
    AstrobinCsvArgs, CreateDbArgs, DumpGradingArgs, ExportArgs, ImportArgs,
    MergeImportedCopiesArgs, MergeRenamedLightsArgs, RegradeArgs,
};
use psf_stacking::ids::ImageId;

/// Runs `psf-guard astrobin-csv`.
pub(super) fn run_astrobin_csv(args: AstrobinCsvArgs) -> Result<()> {
    let AstrobinCsvArgs {
        db,
        target_id,
        project_id,
        include_pending,
        detail,
        filter_ids,
        output,
        image_dirs,
        registry,
    } = args;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_import::astrobin::{AstroBinDetail, AstroBinExportRequest};

    if target_id.is_none() && project_id.is_none() {
        return Err(anyhow::anyhow!("name --target-id or --project-id"));
    }
    let registry_path = match &registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let reg = DbRegistry::load_or_init(&registry_path).ok();
    let db_path = psf_guard_core::db_registry::resolve_db_path(reg.as_ref(), &db)?;
    let mut ids = reg
        .as_ref()
        .and_then(|r| r.astrobin.clone())
        .map(|settings| settings.filter_ids)
        .unwrap_or_default();
    for pair in &filter_ids {
        let (name, id) = pair
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("--filter-id wants NAME=ID, got '{pair}'"))?;
        let id: u32 = id
            .trim()
            .parse()
            .with_context(|| format!("'{id}' is not an AstroBin filter id"))?;
        ids.insert(name.trim().to_string(), id);
    }

    let detail: AstroBinDetail = detail.into();
    // Count calibration frames, and judge which lights can't be
    // calibrated, by the settings the app matches with.
    psf_stacking::calibration::configure(reg.as_ref().and_then(|r| r.calibration.as_ref()));
    let exclude_uncalibrated = psf_stacking::calibration::exclude_uncalibrated_enabled();
    // Full detail reads frames, and so does leaving out the lights
    // that can't be calibrated; only they need the folders.
    let tree = if detail == AstroBinDetail::Full || exclude_uncalibrated {
        let dirs = match image_dirs {
            Some(dirs) if !dirs.is_empty() => dirs,
            _ => reg
                .as_ref()
                .and_then(|r| r.find(&db))
                .map(|e| e.image_dirs.clone())
                .unwrap_or_default(),
        };
        if dirs.is_empty() {
            None
        } else {
            let roots: Vec<PathBuf> = dirs.iter().map(PathBuf::from).collect();
            let refs: Vec<&Path> = roots.iter().map(PathBuf::as_path).collect();
            Some(
                psf_stacking::directory_tree::DirectoryTree::build_multiple(&refs)
                    .context("indexing image directories")?,
            )
        }
    } else {
        None
    };

    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("opening database at {}", db_path.display()))?;
    let export = psf_guard_import::astrobin::export(
        &conn,
        tree.as_ref(),
        &ids,
        &AstroBinExportRequest {
            project_id,
            target_id,
            include_pending,
            detail,
            exclude_uncalibrated,
        },
    )?;
    match &output {
        Some(path) => {
            std::fs::write(path, &export.csv).with_context(|| format!("writing {path}"))?;
            eprintln!(
                "Wrote {} row(s) for {} ({} frame(s), {} night(s)) to {path}",
                export.rows.len(),
                export.scope,
                export.frames,
                export.nights
            );
        }
        None => print!("{}", export.csv),
    }
    for filter in &export.unmapped_filters {
        eprintln!("Filter '{filter}' has no AstroBin id; its filter cell is blank.");
    }
    for note in &export.notes {
        eprintln!("{note}");
    }
    Ok(())
}

/// Runs `psf-guard remove-imported`.
pub(super) fn run_remove_imported(
    db: String,
    dry_run: bool,
    registry: Option<String>,
) -> Result<()> {
    use psf_guard_core::db_registry::DbRegistry;
    use rusqlite::OpenFlags;
    use std::path::PathBuf;

    let registry_path = match &registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let reg = DbRegistry::load_or_init(&registry_path).ok();
    let db_path = psf_guard_core::db_registry::resolve_db_path(reg.as_ref(), &db)?;
    let mut conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("opening database at {}", db_path.display()))?;

    let (projects, targets, plans, images) =
        psf_guard_import::commands::import::remove_imported(&mut conn, dry_run)?;
    println!(
        "Remove-imported {}: {} project(s), {} target(s), {} plan(s), {} image row(s)",
        if dry_run { "(dry-run)" } else { "(live)" },
        projects,
        targets,
        plans,
        images
    );
    Ok(())
}

/// Runs `psf-guard export`.
pub(super) fn run_export(args: ExportArgs) -> Result<()> {
    let ExportArgs {
        db,
        dest,
        include_pending,
        no_calibration,
        project,
        target,
        filter,
        layout,
        link,
        placement,
        local_root,
        remote_root,
        dry_run,
        wbpp: wbpp_args,
        image_dirs,
        registry,
    } = args;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_import::commands::export::{
        execute_plan_with, plan_export, wbpp, ExportLayout, ExportOptions, Placement,
    };
    use rusqlite::OpenFlags;
    use std::path::PathBuf;

    let registry_path = match &registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let reg = DbRegistry::load_or_init(&registry_path).ok();
    let db_path = psf_guard_core::db_registry::resolve_db_path(reg.as_ref(), &db)?;
    // Image dirs: explicit flag > registry entry.
    let dirs = match image_dirs {
        Some(dirs) if !dirs.is_empty() => dirs,
        _ => reg
            .as_ref()
            .and_then(|r| r.find(&db))
            .map(|e| e.image_dirs.clone())
            .unwrap_or_default(),
    };
    if dirs.is_empty() {
        return Err(anyhow::anyhow!(
            "No image directories: pass --image-dirs or use a registry slug \
                     with configured image_dirs."
        ));
    }

    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("opening database at {}", db_path.display()))?;

    // Match calibration frames by the settings the app uses, global
    // and per rig, as a stack in the app would.
    psf_stacking::calibration::configure(reg.as_ref().and_then(|r| r.calibration.as_ref()));
    let options = ExportOptions {
        include_pending,
        project_filter: project,
        target_filter: target,
        filter_name: filter,
        layout: layout.into(),
        exclude_uncalibrated: psf_stacking::calibration::exclude_uncalibrated_enabled(),
        exclude_calibration: no_calibration,
        ..Default::default()
    };
    let placement = if link && placement == crate::cli::args::ExportPlacementArg::Copy {
        Placement::Hardlink
    } else {
        placement.into()
    };
    let files = if placement == Placement::Reference {
        if options.layout != ExportLayout::Wbpp {
            return Err(anyhow::anyhow!(
                "--placement reference only produces the WBPP runner, so it needs \
                         --layout wbpp"
            ));
        }
        psf_guard_core::wbpp_options::WbppFiles::Referenced {
            local_root: local_root.map(PathBuf::from),
            remote_root,
        }
    } else {
        psf_guard_core::wbpp_options::WbppFiles::Placed
    };
    let plan = plan_export(&conn, &dirs, &options)?;
    let dest_root = PathBuf::from(&dest);
    let summary = execute_plan_with(&plan, &dest_root, placement, dry_run, &mut |_, _| {});
    if options.layout == ExportLayout::Wbpp && !dry_run {
        use psf_guard_import::commands::export::write_wbpp_scripts;
        let spec = wbpp::WbppScriptSpec {
            run: psf_guard_core::wbpp_options::WbppRun::default(),
            files,
            options: (&wbpp_args).into(),
            bpp_main: None,
            stale_frames: Vec::new(),
        };
        match write_wbpp_scripts(&plan, &dest_root, &spec) {
            Ok(scripts) => {
                for script in scripts {
                    println!("Wrote {}", script.display());
                }
            }
            // With frames placed, a missing runner is worth reporting
            // but not worth failing the export over. A referenced
            // export IS the runner.
            Err(error) if placement.places_files() => {
                eprintln!("⚠️  No WBPP runner script: {error}")
            }
            Err(error) => return Err(error),
        }
    }

    println!(
        "\nExport {}: planned={}, copied={}, linked={}, reflinked={}, symlinked={}, \
                 referenced={}, already_present={}, missing_files={}, errors={}, {:.2} GiB",
        if dry_run { "(dry-run)" } else { "(live)" },
        summary.planned,
        summary.copied,
        summary.linked,
        summary.reflinked,
        summary.symlinked,
        summary.referenced,
        summary.skipped_existing,
        summary.missing,
        summary.errors,
        summary.bytes as f64 / (1024.0 * 1024.0 * 1024.0),
    );
    for (id, basename) in plan.missing.iter().take(10) {
        if *id == ImageId(0) {
            eprintln!("  ⚠️ calibration frame missing on disk: {basename}");
        } else {
            eprintln!("  ⚠️ missing on disk: image {} ({})", id, basename);
        }
    }
    if plan.missing.len() > 10 {
        eprintln!("  … and {} more missing", plan.missing.len() - 10);
    }
    if let Some(example) = plan.kept_out.first() {
        eprintln!(
            "  ⚠️ left out {} calibration frame(s) graded poor or kept out, e.g. {}",
            plan.kept_out.len(),
            example.display()
        );
    }
    if let Some((id, basename, reason)) = plan.uncalibrated.first() {
        eprintln!(
            "  ⚠️ left out {} light(s) that can't be calibrated, as stacks leave them \
                     out, e.g. image {id} ({basename}): {reason}",
            plan.uncalibrated.len()
        );
    }
    if let Some((id, basename, reason)) = plan.without_flats.first() {
        eprintln!(
            "  ⚠️ exported {} light(s) with no flats, e.g. image {id} ({basename}): \
                     {reason}. To leave such lights out, turn on Settings > Calibration > Stacks \
                     and exports > Leave out lights that can't be calibrated.",
            plan.without_flats.len()
        );
    }
    if let Some(example) = plan.flat_warning_example() {
        eprintln!(
            "  ⚠️ {} light(s) take flats from across a measured change that this \
                     export cannot match as a stack would, e.g. {example}",
            plan.flat_warnings().len()
        );
    }
    if !plan.calibration_settings.is_empty() {
        println!("Calibration frames matched with:");
        for line in &plan.calibration_settings {
            println!("  {line}");
        }
    }
    if !plan.without_darks.is_empty() {
        println!("No darks exported for {}.", plan.without_darks.join(", "));
    }
    if options.layout == ExportLayout::Wbpp && placement.places_files() {
        let stale = wbpp::stale_frames(&plan, &dest_root);
        if let Some(first) = stale.first() {
            eprintln!(
                "  ⚠️ {} file(s) under the frame folders are not part of this export, \
                         e.g. {first}; WBPP would take them. Remove them or export to an \
                         empty folder.",
                stale.len()
            );
        }
    }
    if summary.errors > 0 {
        return Err(anyhow::anyhow!(
            "{} file(s) failed to export",
            summary.errors
        ));
    }
    Ok(())
}

/// Runs `psf-guard create-db`.
pub(super) fn run_create_db(args: CreateDbArgs) -> Result<()> {
    let CreateDbArgs {
        database,
        directories,
        name,
        time_gap_days,
        profile_id,
        dry_run,
        no_register,
        exclude,
        registry,
    } = args;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_core::scan_rules::ScanRules;
    use psf_guard_import::commands::import::{
        collect_image_files, import_frames, print_outcome, scan_frames, ImportOptions,
    };
    use std::path::PathBuf;

    let dirs: Vec<PathBuf> = directories.iter().map(PathBuf::from).collect();
    let rules = ScanRules {
        exclude,
        ..ScanRules::default()
    }
    .normalized();
    rules.validate(&dirs)?;
    let collected = collect_image_files(&dirs, &rules.path_filter(&dirs)?)?;
    let files = collected.files;
    println!("Found {} FITS file(s); reading headers...", files.len());
    let frames = scan_frames(&files);

    let db_path = PathBuf::from(&database);
    let mut conn = psf_stacking::ts_schema::create_fresh_db(&db_path)?;
    println!(
        "Created Target Scheduler database at {} (schema v{})",
        db_path.display(),
        psf_stacking::ts_schema::TS_SCHEMA_VERSION
    );

    let options = ImportOptions {
        time_gap_days,
        profile_id,
        dry_run,
        ..Default::default()
    };
    let mut outcome = import_frames(&mut conn, frames, &options)?;
    outcome.scan_rules = collected.skipped;
    print_outcome(&outcome);

    if dry_run {
        // The bootstrap itself is not rolled back — remove the file
        // so a dry run leaves nothing behind.
        drop(conn);
        std::fs::remove_file(&db_path)
            .with_context(|| format!("removing dry-run database {}", db_path.display()))?;
        println!("Dry run: removed {}", db_path.display());
    } else if !no_register {
        let registry_path = match registry {
            Some(p) => PathBuf::from(p),
            None => DbRegistry::default_path().context("resolving default registry path")?,
        };
        let mut reg = DbRegistry::load_or_init(&registry_path)
            .with_context(|| format!("loading registry at {}", registry_path.display()))?;
        let display_name = name.unwrap_or_else(|| {
            db_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Imported".to_string())
        });
        let entry = reg
            .add(
                display_name,
                db_path.to_string_lossy().into_owned(),
                directories,
                None,
            )?
            .clone();
        reg.save(&registry_path)?;
        println!(
            "Registered as '{}' (slug {}) in {}",
            entry.name,
            entry.id,
            registry_path.display()
        );
    }
    Ok(())
}

/// Runs `psf-guard import`.
pub(super) fn run_import(args: ImportArgs) -> Result<()> {
    let ImportArgs {
        db,
        directories,
        time_gap_days,
        profile_id,
        dry_run,
        no_attach,
        match_radius_deg,
        lights_only,
        calibration_only,
        skip_processed,
        no_pairing,
        accept_other_rigs,
        exclude,
        registry,
        stack_dir,
        cache_dir,
    } = args;
    use psf_guard_core::db_registry::resolve_db_path;
    use psf_guard_core::db_registry::DbRegistry;
    use psf_guard_import::commands::import::{
        collect_image_files, import_frames, print_outcome, scan_frames, ImportOptions,
    };
    use psf_guard_sync::commands::sync::require_pull_capable;
    use rusqlite::OpenFlags;
    use std::path::PathBuf;

    // Prefer a registry slug; fall back to a raw file path.
    let registry_path = match &registry {
        Some(p) => PathBuf::from(p),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let reg = DbRegistry::load_or_init(&registry_path).ok();
    let db_path = resolve_db_path(reg.as_ref(), &db)?;
    // A registered database brings its scan rules; --exclude adds
    // to them. Patterns read from its image folders when the
    // directories sit inside them.
    let entry = reg.as_ref().and_then(|reg| {
        reg.find(&db).or_else(|| {
            reg.databases
                .iter()
                .find(|entry| std::path::Path::new(&entry.db_path) == db_path)
        })
    });
    let mut rules = entry
        .and_then(|entry| entry.scan_rules.clone())
        .unwrap_or_default();
    rules.exclude.extend(exclude);
    let rules = rules.normalized();
    let roots: Vec<PathBuf> = entry
        .map(|entry| entry.image_dirs.iter().map(PathBuf::from).collect())
        .unwrap_or_default();
    rules.validate(&roots)?;

    let dirs: Vec<PathBuf> = directories.iter().map(PathBuf::from).collect();
    let collected = collect_image_files(&dirs, &rules.path_filter(&roots)?)?;
    let files = collected.files;
    println!("Found {} FITS file(s); reading headers...", files.len());
    let frames = scan_frames(&files);

    // READ_WRITE without CREATE: a wrong path must error, not leave a
    // junk sqlite file behind (same rule as screen-fits --regrade-db).
    let mut conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("opening database at {}", db_path.display()))?;
    // Import needs the same v22+ guid columns sync pull does.
    require_pull_capable(&conn)?;

    let options = ImportOptions {
        time_gap_days,
        profile_id,
        dry_run,
        attach_existing: !no_attach,
        match_radius_deg,
        match_by_position: rules.match_by_position,
        scope: if lights_only {
            psf_guard_core::import_settings::ImportScope::Lights
        } else if calibration_only {
            psf_guard_core::import_settings::ImportScope::Calibration
        } else {
            psf_guard_core::import_settings::ImportScope::All
        },
        skip_processed,
        pair_derivatives: !no_pairing,
        accept_other_rigs,
        only_new: false,
        light_filter: rules.light_filter(),
        // A person ran this import; it creates what matches nothing.
        new_targets: psf_guard_core::import_settings::NewTargets::Create,
        admit_removed_names: false,
        // The folders named here may not be all of the catalog's.
        find_files: None,
    };
    let mut outcome = import_frames(&mut conn, frames, &options)?;
    outcome.scan_rules = collected.skipped;
    // WBPP master lights with a target become WBPP stacks, as the
    // server's folder import makes them.
    let wbpp_note = if !outcome.dry_run
        && outcome
            .wbpp_masters
            .iter()
            .any(|plan| plan.target_id.is_some())
    {
        use psf_guard_stack_preview::wbpp_stacks;
        let default_caches = [
            PathBuf::from(psf_guard_core::config::DEFAULT_CACHE_DIRECTORY),
            dirs::cache_dir()
                .unwrap_or_else(|| std::env::temp_dir().join("psf-guard-cache"))
                .join("psf-guard"),
        ];
        let found = match entry {
            Some(entry) => wbpp_stacks::find_stack_root(
                reg.as_ref().and_then(|reg| reg.storage.as_ref()),
                &entry.id,
                stack_dir.as_deref().map(std::path::Path::new),
                cache_dir.as_deref().map(std::path::Path::new),
                &default_caches,
            )
            .map(|root| (root, entry.id.clone())),
            None => Err("the database is not in the registry, so PSF Guard \
                                 does not know where its stacks go"
                .to_string()),
        };
        match found {
            Ok((stack_root, database_id)) => {
                std::fs::create_dir_all(&stack_root)
                    .with_context(|| format!("creating stack folder {}", stack_root.display()))?;
                wbpp_stacks::import_planned(
                    psf_guard_stack_preview::made_elsewhere::StackStore {
                        stack_root: &stack_root,
                        database_id: &database_id,
                    },
                    &mut outcome.wbpp_masters,
                );
                let shown = std::path::absolute(&stack_root).unwrap_or(stack_root);
                Some(format!("WBPP stacks are in {}", shown.display()))
            }
            Err(reason) => Some(format!("WBPP masters not added: {reason}")),
        }
    } else {
        None
    };
    print_outcome(&outcome);
    if let Some(note) = wbpp_note {
        println!("  {note}");
    }
    Ok(())
}

/// Runs `psf-guard merge-renamed-lights`.
pub(super) fn run_merge_renamed_lights(args: MergeRenamedLightsArgs) -> Result<()> {
    let MergeRenamedLightsArgs {
        db,
        apply,
        cache_dir,
        registry,
    } = args;
    use psf_guard_frames::renamed_lights::{self, FileFinder, HeldPair, RenamedPair};
    let (registry_path, entry) = removal_entry(registry, &db)?;
    let missing: Vec<&String> = entry
        .image_dirs
        .iter()
        .filter(|dir| !std::path::Path::new(dir).is_dir())
        .collect();
    if let Some(dir) = missing.first() {
        anyhow::bail!(
            "image folder {dir} is missing; a light whose file is there would look \
                     renamed. Connect it, or remove it from the database, first."
        );
    }
    let protected = reported_image_guids(&registry_path)?;
    let roots: Vec<std::path::PathBuf> = entry
        .image_dirs
        .iter()
        .map(std::path::PathBuf::from)
        .collect();
    let refs: Vec<&std::path::Path> = roots.iter().map(|root| root.as_path()).collect();
    let tree = psf_stacking::directory_tree::DirectoryTree::build_multiple(&refs)
        .context("indexing image directories")?;
    let finder = FileFinder::in_folders(Some(std::sync::Arc::new(tree)), roots, None);
    let show = |pairs: &[RenamedPair], held: &[HeldPair], verb: &str| {
        for pair in pairs {
            println!(
                "{verb} #{} {} <- #{} {}{}",
                pair.kept.id,
                pair.kept.file_name,
                pair.twin.id,
                pair.twin.file_name,
                if pair.takes_grade {
                    " (takes its grade)"
                } else {
                    ""
                }
            );
            for copy in pair.copies.iter().chain(&pair.twin_copies) {
                println!("      and its copy #{} {}", copy.id, copy.file_name);
            }
        }
        for held in held {
            println!(
                "KEEP  #{} {} and #{} {}: {}",
                held.kept.id, held.kept.file_name, held.twin.id, held.twin.file_name, held.reason
            );
        }
    };
    let path = std::path::Path::new(&entry.db_path);
    if !apply {
        let conn = psf_guard_frames::ts_guids::open_existing(path, false)?;
        let report = renamed_lights::plan(&conn, &finder, &protected)?;
        show(&report.pairs, &report.held, "MERGE");
        println!(
            "\n{} pair(s) to merge, {} left alone.",
            report.pairs.len(),
            report.held.len()
        );
        if !report.pairs.is_empty() {
            println!("Preview only; run again with --apply to merge them.");
        }
        return Ok(());
    }
    let repaired = renamed_lights::repair_database(path, &finder, &protected)?;
    show(&repaired.outcome.merged, &repaired.outcome.held, "MERGED");
    let removed: Vec<psf_guard_frames::commands::reject_removal::RemovedFrame> = repaired
        .outcome
        .merged
        .iter()
        .flat_map(|pair| pair.removed())
        .map(
            |light| psf_guard_frames::commands::reject_removal::RemovedFrame {
                image_id: light.id,
                guid: light.guid.clone(),
                project_id: light.project_id,
                target_id: light.target_id,
            },
        )
        .collect();
    let caches = std::path::Path::new(&cache_dir).join(&entry.id);
    let forgotten =
        psf_guard_frames::commands::reject_removal::forget_image_caches(&caches, &removed);
    if forgotten > 0 {
        println!(
            "Deleted {forgotten} cache file(s) under {}.",
            caches.display()
        );
    }
    match &repaired.backup {
        Some(backup) => println!(
            "Merged {} pair(s). The database was copied first to {}.",
            repaired.outcome.merged.len(),
            backup.display()
        ),
        None => println!("Nothing to merge; nothing was changed."),
    }
    Ok(())
}

/// Runs `psf-guard merge-imported-copies`.
pub(super) fn run_merge_imported_copies(args: MergeImportedCopiesArgs) -> Result<()> {
    let MergeImportedCopiesArgs {
        db,
        apply,
        cache_dir,
        registry,
    } = args;
    use psf_guard_frames::imported_copies::{self, FoldOutcome, FoldPlan, Keepers};
    let (registry_path, entry) = removal_entry(registry, &db)?;
    let keepers = Keepers {
        reported: reported_image_guids(&registry_path)?,
        planned_projects: planned_project_guids(&registry_path)?,
    };
    let show = |plan: &FoldPlan, verb: &str| {
        for group in &plan.groups {
            for copy in &group.copies {
                println!(
                    "{verb} #{} {} ({}) <- #{} {} ({}){}",
                    group.kept.id,
                    group.kept.file_name,
                    group.kept.target.as_deref().unwrap_or("no target"),
                    copy.id,
                    copy.file_name,
                    copy.target.as_deref().unwrap_or("no target"),
                    if group.grade_from_copy(copy) {
                        " (takes its grade)"
                    } else {
                        ""
                    }
                );
            }
        }
        for held in &plan.held {
            println!(
                "KEEP  #{} {} and {} cop{}: {}",
                held.kept.id,
                held.kept.file_name,
                held.copies.len(),
                if held.copies.len() == 1 { "y" } else { "ies" },
                held.reason
            );
        }
        for project in &plan.projects {
            println!(
                "DELETE project #{} {} ({} target(s), {} exposure plan(s))",
                project.id,
                project.name,
                project.targets.len(),
                project.exposure_plans
            );
        }
        for kept in &plan.kept_projects {
            println!("KEEP  project #{} {}: {}", kept.id, kept.name, kept.reason);
        }
    };
    let path = std::path::Path::new(&entry.db_path);
    let summary = |plan: &FoldPlan| {
        format!(
            "{} light(s) with imported copies, {} left alone, {} empty project(s) to delete",
            plan.groups.len(),
            plan.held.len(),
            plan.projects.len()
        )
    };
    if !apply {
        let conn = psf_guard_frames::ts_guids::open_existing(path, false)?;
        let plan = imported_copies::plan(&conn, &keepers)?;
        show(&plan, "MERGE");
        println!("\n{}.", summary(&plan));
        if !plan.is_empty() {
            println!("Preview only; run again with --apply to make these changes.");
        }
        return Ok(());
    }
    let repaired = imported_copies::repair_database(path, None, &keepers)?;
    let FoldOutcome::Folded(plan) = repaired.outcome else {
        anyhow::bail!("the database changed while it was being merged; nothing was changed");
    };
    show(&plan, "MERGED");
    let removed: Vec<psf_guard_frames::commands::reject_removal::RemovedFrame> = plan
        .removed()
        .map(
            |light| psf_guard_frames::commands::reject_removal::RemovedFrame {
                image_id: light.id,
                guid: light.guid.clone(),
                project_id: light.project_id,
                target_id: light.target_id,
            },
        )
        .collect();
    let caches = std::path::Path::new(&cache_dir).join(&entry.id);
    let forgotten =
        psf_guard_frames::commands::reject_removal::forget_image_caches(&caches, &removed);
    if forgotten > 0 {
        println!(
            "Deleted {forgotten} cache file(s) under {}.",
            caches.display()
        );
    }
    match &repaired.backup {
        Some(backup) => println!(
            "\n{}. The database was copied first to {}.",
            summary(&plan),
            backup.display()
        ),
        None => println!("Nothing to merge or delete; nothing was changed."),
    }
    Ok(())
}

/// Runs `psf-guard fill-guids`.
pub(super) fn run_fill_guids(cli: &GlobalArgs, dry_run: bool) -> Result<()> {
    let path = std::path::Path::new(&cli.database);
    let conn = psf_guard_frames::ts_guids::open_existing(path, false)?;
    let gaps = psf_guard_frames::ts_guids::missing_guids(&conn)?;
    drop(conn);
    for gap in &gaps {
        println!(
            "{:<18} {:>7} of {:>7} rows without a GUID",
            gap.table, gap.missing, gap.total
        );
    }
    let missing = psf_guard_frames::ts_guids::total_missing(&gaps);
    if gaps.is_empty() {
        println!(
            "This database predates Target Scheduler's GUID columns (schema 22); nothing to fill."
        );
    } else if missing == 0 {
        println!("Every row has a GUID.");
    } else if dry_run {
        println!("Dry run: {missing} rows would get a GUID.");
    } else {
        let conn = psf_guard_frames::ts_guids::open_existing(path, true)?;
        let outcome = psf_guard_frames::ts_guids::fill(&conn, path)?;
        if let Some(backup) = &outcome.backup {
            println!("Copied the database to {}", backup.display());
        }
        println!(
            "Gave {} rows a GUID.",
            psf_guard_frames::ts_guids::total_missing(&outcome.filled)
        );
    }
    Ok(())
}

/// Opens the database given before the command's name.
fn open_global_database(cli: &GlobalArgs) -> Result<Connection> {
    Connection::open(&cli.database)
        .with_context(|| format!("Failed to open database: {}", cli.database))
}

/// Runs `psf-guard dump-grading`.
pub(super) fn run_dump_grading(cli: &GlobalArgs, args: DumpGradingArgs) -> Result<()> {
    let DumpGradingArgs {
        status,
        project,
        target,
        format,
    } = args;
    let conn = open_global_database(cli)?;
    dump_grading_results(&conn, status, project, target, &format)
}

/// Runs `psf-guard list-projects`.
pub(super) fn run_list_projects(cli: &GlobalArgs) -> Result<()> {
    list_projects(&open_global_database(cli)?)
}

/// Runs `psf-guard list-targets`.
pub(super) fn run_list_targets(cli: &GlobalArgs, project: &str) -> Result<()> {
    list_targets(&open_global_database(cli)?, project)
}

/// Runs `psf-guard show-images`.
pub(super) fn run_show_images(cli: &GlobalArgs, ids: &str) -> Result<()> {
    show_images(&open_global_database(cli)?, ids)
}

/// Runs `psf-guard update-grade`.
pub(super) fn run_update_grade(
    cli: &GlobalArgs,
    id: ImageId,
    status: &str,
    reason: Option<String>,
) -> Result<()> {
    update_grade(&open_global_database(cli)?, id, status, reason)
}

/// Runs `psf-guard regrade`.
pub(super) fn run_regrade(args: RegradeArgs) -> Result<()> {
    let RegradeArgs {
        database,
        dry_run,
        target,
        project,
        days,
        reset,
        stat_options,
    } = args;
    let conn = Connection::open(&database)
        .with_context(|| format!("Failed to open database: {}", database))?;

    let stat_config = stat_options.to_grading_config();
    regrade_images(&conn, dry_run, target, project, days, &reset, stat_config)
}

pub(super) fn run_query(args: crate::cli::args::QueryArgs) -> Result<()> {
    use crate::cli::args::QueryFormat;
    use psf_guard_catalog::frame_query::{offline_evidence, Selection};
    use psf_guard_core::db_registry::{resolve_db_path, DbRegistry};
    use std::io::Write;
    let query = Selection::parse(&args.scope, &args.expression, &args.sort)?;
    if query.needs("calibration") || query.needs("flat") {
        anyhow::bail!("Query calibration findings and flat groups on the server.");
    }
    // Never migrate the registry or open a writer for a query.
    let registry_path = args.registry.or_else(|| DbRegistry::default_path().ok());
    let registry = registry_path
        .as_deref()
        .filter(|p| p.exists())
        .map(|p| -> Result<DbRegistry> { Ok(serde_json::from_slice(&std::fs::read(p)?)?) })
        .transpose()?;
    let path = resolve_db_path(registry.as_ref(), &args.db)?;
    let entry = registry
        .as_ref()
        .and_then(|r| r.find_by_path(&path.to_string_lossy()));
    let cache = args.catalog_cache.or_else(|| {
        let root = registry.as_ref()?.storage.as_ref()?.cache_dir.as_deref()?;
        Some(Path::new(root).join(&entry?.id))
    });
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let lights = psf_stacking::db::images::query_scoped(
        &psf_stacking::db::Database::new(&conn),
        None,
        None,
        None,
        None,
        0,
    )?;
    let nights = psf_stacking::calibration::LightNights::load(&conn, None);
    let evidence = if query.needs_analysis() {
        let roots: Vec<_> = entry
            .into_iter()
            .flat_map(|e| e.image_dirs.iter().map(PathBuf::from))
            .collect();
        offline_evidence(&conn, &lights, cache.as_deref(), &roots)?
    } else {
        Default::default()
    };
    let indices = query.indices(&lights, &nights, &evidence);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    if !args.paths {
        match args.format {
            QueryFormat::Json => write!(out, "[")?,
            QueryFormat::Table => writeln!(out, "ID\tPROJECT\tTARGET\tFILTER\tGRADE\tPATH")?,
            QueryFormat::Csv => writeln!(out, "id,project,target,filter,status,path")?,
        }
    }
    for (i, row) in indices.into_iter().enumerate() {
        let (image, project, target) = &lights[row];
        let metadata: serde_json::Value = serde_json::from_str(&image.metadata).unwrap_or_default();
        let path = metadata["FileName"].as_str().unwrap_or_default();
        let grade = match image.grading_status {
            0 => "pending",
            1 => "accepted",
            2 => "rejected",
            _ => "unknown",
        };
        let id = image.id;
        let filter = &image.filter_name;
        if args.paths {
            if !path.is_empty() {
                writeln!(out, "{path}")?
            }
            continue;
        }
        match args.format {
            QueryFormat::Json => {
                if i > 0 {
                    write!(out, ",")?
                }
                serde_json::to_writer(
                    &mut out,
                    &serde_json::json!({"id":id,"project":project,"target":target,"filter":filter,"status":grade,"path":path}),
                )?;
            }
            QueryFormat::Table => {
                writeln!(out, "{id}\t{project}\t{target}\t{filter}\t{grade}\t{path}")?
            }
            QueryFormat::Csv => {
                write!(out, "{id}")?;
                for s in [project.as_str(), target, filter, grade, path] {
                    write!(out, ",\"{}\"", s.replace('"', "\"\""))?;
                }
                writeln!(out)?;
            }
        }
    }
    if !args.paths && matches!(args.format, QueryFormat::Json) {
        writeln!(out, "]")?
    }
    out.flush()?;
    Ok(())
}
