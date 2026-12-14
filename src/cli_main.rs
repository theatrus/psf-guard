use anyhow::{Context, Result};
use clap::Parser;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

use crate::cli::{Cli, Commands};
use crate::commands::{
    analyze_fits_and_compare, annotate_stars, benchmark_psf, dump_grading_results,
    filter_rejected_files, list_projects, list_targets, read_fits, regrade_images, screen_fits,
    show_images, stretch_to_png, studio_store, update_grade,
};

struct SyncPair {
    from_path: PathBuf,
    to_path: PathBuf,
    source: Connection,
    destination: Connection,
}

/// Resolve registry slugs or file paths, reject self-sync, and open one
/// read-only source plus one existing read-write destination.
fn open_sync_pair(from: &str, to: &str, registry: Option<&str>) -> Result<SyncPair> {
    use crate::commands::sync::resolve_db_path;
    use crate::db_registry::DbRegistry;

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
    crate::calibration::migrate_existing(&destination)
        .with_context(|| format!("upgrading PSF Guard tables in {}", to_path.display()))?;

    Ok(SyncPair {
        from_path,
        to_path,
        source,
        destination,
    })
}

/// The API token `psf-guard studio` and `psf-guard studio-sources` send:
/// `--token` when it is given, else `PSF_GUARD_TOKEN`, which PSF Studio
/// sets because an argument is visible in `ps`. A token given on the
/// command line wins, so a variable left set for another server is not
/// sent in its place.
fn studio_token(argument: Option<String>, environment: Option<String>) -> Option<String> {
    let given = |value: Option<String>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    given(argument).or_else(|| given(environment))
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

pub fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::DumpGrading {
            status,
            project,
            target,
            format,
        } => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            dump_grading_results(&conn, status, project, target, &format)?;
        }
        Commands::AstrobinCsv {
            db,
            target_id,
            project_id,
            include_pending,
            detail,
            filter_ids,
            output,
            image_dirs,
            registry,
        } => {
            use crate::astrobin::{AstroBinDetail, AstroBinExportRequest};
            use crate::db_registry::DbRegistry;

            if target_id.is_none() && project_id.is_none() {
                return Err(anyhow::anyhow!("name --target-id or --project-id"));
            }
            let registry_path = match &registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let reg = DbRegistry::load_or_init(&registry_path).ok();
            let db_path = crate::commands::sync::resolve_db_path(reg.as_ref(), &db)?;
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
            crate::calibration::configure(reg.as_ref().and_then(|r| r.calibration.as_ref()));
            let exclude_uncalibrated = crate::calibration::exclude_uncalibrated_enabled();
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
                        crate::directory_tree::DirectoryTree::build_multiple(&refs)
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
            let export = crate::astrobin::export(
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
        }
        Commands::ListProjects => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            list_projects(&conn)?;
        }
        Commands::RemoveImported {
            db,
            dry_run,
            registry,
        } => {
            use crate::db_registry::DbRegistry;
            use rusqlite::OpenFlags;
            use std::path::PathBuf;

            let registry_path = match &registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let reg = DbRegistry::load_or_init(&registry_path).ok();
            let db_path = crate::commands::sync::resolve_db_path(reg.as_ref(), &db)?;
            let mut conn = Connection::open_with_flags(
                &db_path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
            )
            .with_context(|| format!("opening database at {}", db_path.display()))?;

            let (projects, targets, plans, images) =
                crate::commands::import::remove_imported(&mut conn, dry_run)?;
            println!(
                "Remove-imported {}: {} project(s), {} target(s), {} plan(s), {} image row(s)",
                if dry_run { "(dry-run)" } else { "(live)" },
                projects,
                targets,
                plans,
                images
            );
        }
        Commands::Export {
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
        } => {
            use crate::commands::export::{
                execute_plan_with, plan_export, wbpp, ExportLayout, ExportOptions, Placement,
            };
            use crate::db_registry::DbRegistry;
            use rusqlite::OpenFlags;
            use std::path::PathBuf;

            let registry_path = match &registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let reg = DbRegistry::load_or_init(&registry_path).ok();
            let db_path = crate::commands::sync::resolve_db_path(reg.as_ref(), &db)?;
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
            crate::calibration::configure(reg.as_ref().and_then(|r| r.calibration.as_ref()));
            let options = ExportOptions {
                include_pending,
                project_filter: project,
                target_filter: target,
                filter_name: filter,
                layout: layout.into(),
                exclude_uncalibrated: crate::calibration::exclude_uncalibrated_enabled(),
                exclude_calibration: no_calibration,
                ..Default::default()
            };
            let placement = if link && placement == crate::cli::ExportPlacementArg::Copy {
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
                wbpp::WbppFiles::Referenced {
                    local_root: local_root.map(PathBuf::from),
                    remote_root,
                }
            } else {
                wbpp::WbppFiles::Placed
            };
            let plan = plan_export(&conn, &dirs, &options)?;
            let dest_root = PathBuf::from(&dest);
            let summary = execute_plan_with(&plan, &dest_root, placement, dry_run, &mut |_, _| {});
            if options.layout == ExportLayout::Wbpp && !dry_run {
                use crate::commands::export::write_wbpp_scripts;
                let spec = wbpp::WbppScriptSpec {
                    run: wbpp::WbppRun::default(),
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
                if *id == 0 {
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
        }
        Commands::CreateDb {
            database,
            directories,
            name,
            time_gap_days,
            profile_id,
            dry_run,
            no_register,
            exclude,
            registry,
        } => {
            use crate::commands::import::{
                collect_image_files, import_frames, print_outcome, scan_frames,
                scan_rules::ScanRules, ImportOptions,
            };
            use crate::db_registry::DbRegistry;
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
            let mut conn = crate::ts_schema::create_fresh_db(&db_path)?;
            println!(
                "Created Target Scheduler database at {} (schema v{})",
                db_path.display(),
                crate::ts_schema::TS_SCHEMA_VERSION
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
                    None => {
                        DbRegistry::default_path().context("resolving default registry path")?
                    }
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
        }
        Commands::Import {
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
        } => {
            use crate::commands::import::{
                collect_image_files, import_frames, print_outcome, scan_frames, ImportOptions,
            };
            use crate::commands::sync::{require_pull_capable, resolve_db_path};
            use crate::db_registry::DbRegistry;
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
                    crate::commands::import::ImportScope::Lights
                } else if calibration_only {
                    crate::commands::import::ImportScope::Calibration
                } else {
                    crate::commands::import::ImportScope::All
                },
                skip_processed,
                pair_derivatives: !no_pairing,
                accept_other_rigs,
                only_new: false,
                light_filter: rules.light_filter(),
                // A person ran this import; it creates what matches nothing.
                new_targets: crate::commands::import::NewTargets::Create,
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
                use crate::server::stack_preview::wbpp_stacks;
                let default_caches = [
                    PathBuf::from(crate::config::DEFAULT_CACHE_DIRECTORY),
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
                        std::fs::create_dir_all(&stack_root).with_context(|| {
                            format!("creating stack folder {}", stack_root.display())
                        })?;
                        wbpp_stacks::import_planned(
                            wbpp_stacks::StackStore {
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
        }
        Commands::ListTargets { project } => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            list_targets(&conn, &project)?;
        }
        Commands::MoveRejects {
            db,
            dry_run,
            reject_segment,
            reject_depth,
            sidecar_exts,
            registry,
            project,
            target,
            verbose,
        } => {
            use crate::commands::reject_archive::{
                ensure_archive_schema, move_rejects, require_target_scheduler_guid, resolve_config,
                MoveRejectsOptions,
            };
            use crate::db_registry::DbRegistry;
            use std::path::PathBuf;

            let registry_path = match registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let db_registry = DbRegistry::load_or_init(&registry_path)
                .with_context(|| format!("loading registry at {}", registry_path.display()))?;
            let entry = db_registry
                .find(&db)
                .ok_or_else(|| anyhow::anyhow!(
                    "No database with slug '{}' in {} (use `psf-guard server` once to register, or hand-edit the file).",
                    db,
                    registry_path.display(),
                ))?;
            if entry.image_dirs.is_empty() {
                return Err(anyhow::anyhow!(
                    "Database '{}' has no image_dirs configured in the registry; \
                     archiving needs to know where to search for files.",
                    db
                ));
            }

            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            require_target_scheduler_guid(&conn)?;
            // Dry-run must not write to the DB — defer table creation to live
            // runs. move_rejects tolerates a missing table in dry-run mode.
            if !dry_run {
                ensure_archive_schema(&conn)?;
            }

            let resolved = resolve_config(
                entry.reject_archive.as_ref(),
                reject_segment.as_deref(),
                reject_depth,
                sidecar_exts.as_deref(),
            )?;

            let options = MoveRejectsOptions {
                config: resolved,
                project_filter: project,
                target_filter: target,
                dry_run,
                source_db_slug: entry.id.clone(),
                verbose,
            };

            let summary = move_rejects(&conn, &entry.image_dirs, &options)?;
            println!(
                "\nReject archive {}: planned={}, archived={}, already_archived={}, missing_archive={}, not_found={}, errors={}, copies_moved={}, copies_left={}",
                if dry_run { "(dry-run)" } else { "(live)" },
                summary.planned,
                summary.archived,
                summary.already_archived,
                summary.missing_archive,
                summary.not_found_on_disk,
                summary.errors,
                summary.copies_moved,
                summary.copies_left,
            );
        }

        Commands::RestoreRejects {
            db,
            all,
            image_id,
            guid,
            dry_run,
            registry,
            verbose,
        } => {
            use crate::commands::reject_archive::{
                require_target_scheduler_guid, restore_rejects, RestoreRejectsOptions,
            };
            use crate::db_registry::DbRegistry;
            use std::path::PathBuf;

            let registry_path = match registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let db_registry = DbRegistry::load_or_init(&registry_path)
                .with_context(|| format!("loading registry at {}", registry_path.display()))?;
            let entry = db_registry
                .find(&db)
                .ok_or_else(|| anyhow::anyhow!(
                    "No database with slug '{}' in {} (use `psf-guard server` once to register, or hand-edit the file).",
                    db,
                    registry_path.display(),
                ))?;

            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            require_target_scheduler_guid(&conn)?;

            let options = RestoreRejectsOptions {
                restore_all: all,
                image_id_filter: image_id,
                guid_filter: guid,
                dry_run,
                verbose,
            };

            let summary = restore_rejects(&conn, &options)?;
            println!(
                "\nRestore rejects {}: planned={}, restored={} (with_suffix={}), skipped_still_rejected={}, missing_archive={}, errors={}, copies_restored={}",
                if dry_run { "(dry-run)" } else { "(live)" },
                summary.planned,
                summary.restored,
                summary.restored_with_suffix,
                summary.skipped_still_rejected,
                summary.missing_archive,
                summary.errors,
                summary.copies_restored,
            );
        }

        Commands::RemoveRejects {
            db,
            days,
            retention_days,
            project_id,
            target_id,
            apply,
            cache_dir,
            registry,
        } => {
            use crate::commands::reject_removal::{self, PlanOptions, Scope};
            let (registry_path, entry) = removal_entry(registry, &db)?;
            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            let protected = reported_image_guids(&registry_path)?;
            let now = chrono::Utc::now().timestamp();
            let options = PlanOptions {
                scope: Scope {
                    project_id,
                    target_id,
                },
                min_age_days: days,
                now,
                protected_guids: &protected,
            };
            let plan = reject_removal::plan(&conn, &entry.image_dirs, &options)?;
            for frame in &plan.frames {
                println!(
                    "REMOVE  #{} {} {}",
                    frame.image_id,
                    frame.target_name,
                    frame.file_name.as_deref().unwrap_or("(no file name)")
                );
                for file in &frame.files {
                    println!("        {:?} {}", file.kind, file.path.display());
                }
            }
            for skipped in &plan.skipped {
                println!(
                    "KEEP    #{} {} {}: {}",
                    skipped.image_id,
                    skipped.target_name,
                    skipped.file_name.as_deref().unwrap_or(""),
                    skipped.reason
                );
            }
            println!(
                "\n{} frame(s) to remove ({:.1} MB, {} without files), {} kept, {} rejected less than {} day(s) ago",
                plan.frames.len(),
                plan.bytes as f64 / 1_048_576.0,
                plan.without_files,
                plan.skipped.len(),
                plan.waiting,
                days
            );
            if !apply {
                println!("Preview only; run again with --apply to remove them.");
                return Ok(());
            }
            let report = reject_removal::apply(
                &conn,
                &entry.image_dirs,
                &options,
                &plan.digest,
                retention_days,
            )?;
            for failed in &report.failed {
                println!(
                    "FAILED  #{} {}: {}",
                    failed.image_id, failed.target_name, failed.reason
                );
            }
            let caches = std::path::Path::new(&cache_dir).join(&entry.id);
            let forgotten = reject_removal::forget_image_caches(&caches, &report.removed);
            if forgotten > 0 {
                println!(
                    "Deleted {forgotten} cache file(s) under {}.",
                    caches.display()
                );
            }
            println!(
                "Removed {} frame(s) in batch {}; {} file(s), {:.1} MB in the trash until {}.",
                report.removed.len(),
                report.batch_id,
                report.files_moved,
                report.bytes as f64 / 1_048_576.0,
                chrono::DateTime::from_timestamp(report.trash_until, 0)
                    .map(|at| at.format("%Y-%m-%d").to_string())
                    .unwrap_or_default()
            );
        }

        Commands::MergeRenamedLights {
            db,
            apply,
            cache_dir,
            registry,
        } => {
            use crate::renamed_lights::{self, FileFinder, HeldPair, RenamedPair};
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
            let tree = crate::directory_tree::DirectoryTree::build_multiple(&refs)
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
                        held.kept.id,
                        held.kept.file_name,
                        held.twin.id,
                        held.twin.file_name,
                        held.reason
                    );
                }
            };
            let path = std::path::Path::new(&entry.db_path);
            if !apply {
                let conn = crate::ts_guids::open_existing(path, false)?;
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
            let removed: Vec<crate::commands::reject_removal::RemovedFrame> = repaired
                .outcome
                .merged
                .iter()
                .flat_map(|pair| pair.removed())
                .map(|light| crate::commands::reject_removal::RemovedFrame {
                    image_id: light.id,
                    guid: light.guid.clone(),
                    project_id: light.project_id,
                    target_id: light.target_id,
                })
                .collect();
            let caches = std::path::Path::new(&cache_dir).join(&entry.id);
            let forgotten = crate::commands::reject_removal::forget_image_caches(&caches, &removed);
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
        }

        Commands::MergeImportedCopies {
            db,
            apply,
            cache_dir,
            registry,
        } => {
            use crate::imported_copies::{self, FoldOutcome, FoldPlan, Keepers};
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
                let conn = crate::ts_guids::open_existing(path, false)?;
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
                anyhow::bail!(
                    "the database changed while it was being merged; nothing was changed"
                );
            };
            show(&plan, "MERGED");
            let removed: Vec<crate::commands::reject_removal::RemovedFrame> = plan
                .removed()
                .map(|light| crate::commands::reject_removal::RemovedFrame {
                    image_id: light.id,
                    guid: light.guid.clone(),
                    project_id: light.project_id,
                    target_id: light.target_id,
                })
                .collect();
            let caches = std::path::Path::new(&cache_dir).join(&entry.id);
            let forgotten = crate::commands::reject_removal::forget_image_caches(&caches, &removed);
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
        }

        Commands::RestoreRemoved {
            db,
            batch,
            guid,
            cache_dir,
            registry,
        } => {
            use crate::commands::reject_removal::{self, RestoreSelection};
            if batch.is_none() && guid.is_empty() {
                anyhow::bail!("Give a --batch or at least one --guid to restore.");
            }
            let (_, entry) = removal_entry(registry, &db)?;
            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            let report = reject_removal::restore(
                &conn,
                &RestoreSelection {
                    batch_id: batch,
                    guids: guid,
                },
            )?;
            for failed in &report.failed {
                println!(
                    "KEPT    {}: {}",
                    failed.guid.as_deref().unwrap_or(""),
                    failed.reason
                );
            }
            for renamed in &report.renamed {
                println!("RENAMED {renamed}");
            }
            let restored: Vec<reject_removal::RemovedFrame> = report
                .restored
                .iter()
                .map(|frame| reject_removal::RemovedFrame {
                    image_id: frame.image_id,
                    guid: frame.guid.clone(),
                    project_id: frame.project_id,
                    target_id: frame.target_id,
                })
                .collect();
            reject_removal::forget_image_caches(
                &std::path::Path::new(&cache_dir).join(&entry.id),
                &restored,
            );
            println!(
                "Restored {} frame(s); {} could not be restored.",
                report.restored.len(),
                report.failed.len()
            );
        }

        Commands::ListRemoved { db, registry } => {
            let (_, entry) = removal_entry(registry, &db)?;
            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            let day = |at: i64| {
                chrono::DateTime::from_timestamp(at, 0)
                    .map(|at| at.format("%Y-%m-%d").to_string())
                    .unwrap_or_default()
            };
            let batches = crate::commands::reject_removal::batches(&conn)?;
            if batches.is_empty() {
                println!("Nothing has been removed from {db}.");
            }
            for batch in batches {
                println!(
                    "{}  removed {}  {} frame(s)  {:.1} MB  {}",
                    batch.batch_id,
                    day(batch.removed_at),
                    batch.frames,
                    batch.bytes as f64 / 1_048_576.0,
                    if batch.purged == batch.frames {
                        "purged".to_string()
                    } else if batch.files_deleted == batch.frames {
                        "files deleted".to_string()
                    } else {
                        format!("in the trash until {}", day(batch.trash_until))
                    }
                );
            }
        }

        Commands::PurgeRemoved {
            db,
            batch,
            registry,
        } => {
            let (_, entry) = removal_entry(registry, &db)?;
            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            let report = crate::commands::reject_removal::purge(
                &conn,
                batch.as_deref(),
                chrono::Utc::now().timestamp(),
            )?;
            println!(
                "Purged the saved rows of {} removed frame(s), {:.1} MB.",
                report.frames,
                report.bytes as f64 / 1_048_576.0
            );
        }

        Commands::EmptyRejectTrash { db, registry } => {
            let (_, entry) = removal_entry(registry, &db)?;
            let conn = Connection::open(&entry.db_path)
                .with_context(|| format!("opening database at {}", entry.db_path))?;
            let report = crate::commands::reject_removal::empty_trash(
                &conn,
                chrono::Utc::now().timestamp(),
            )?;
            for problem in &report.problems {
                println!("KEPT    {problem}");
            }
            println!(
                "Deleted {} file(s), {:.1} MB, of {} removed frame(s).",
                report.files_deleted,
                report.bytes as f64 / 1_048_576.0,
                report.frames
            );
        }

        Commands::FilterRejected {
            database,
            base_dir,
            dry_run,
            project,
            target,
            verbose,
            stat_options,
        } => {
            eprintln!(
                "⚠️  `filter-rejected` is deprecated. It renames `LIGHT/` → \
                 `LIGHT_REJECT/` as a sibling under the same project root, \
                 which PixInsight's bulk-load workflows still pick up.\n   \
                 For an out-of-tree archive with idempotency, sidecar moves, \
                 and recorded restore paths, register the DB in the registry \
                 (run `psf-guard server <db> <dirs>` once) and use:\n     \
                 psf-guard move-rejects --db <slug>\n   See \
                 docs/design/reject-archive.md for the full design. `filter-rejected` \
                 still works for now and retains its statistical-analysis \
                 flags that the new command does not duplicate.\n"
            );
            let conn = Connection::open(&database)
                .with_context(|| format!("Failed to open database: {}", database))?;

            let stat_config = stat_options.to_grading_config();
            filter_rejected_files(
                &conn,
                &base_dir,
                dry_run,
                project,
                target,
                stat_config,
                verbose,
            )?;
        }
        Commands::Regrade {
            database,
            dry_run,
            target,
            project,
            days,
            reset,
            stat_options,
        } => {
            let conn = Connection::open(&database)
                .with_context(|| format!("Failed to open database: {}", database))?;

            let stat_config = stat_options.to_grading_config();
            regrade_images(&conn, dry_run, target, project, days, &reset, stat_config)?;
        }
        Commands::ShowImages { ids } => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            show_images(&conn, &ids)?;
        }
        Commands::FillGuids { dry_run } => {
            let path = std::path::Path::new(&cli.database);
            let conn = crate::ts_guids::open_existing(path, false)?;
            let gaps = crate::ts_guids::missing_guids(&conn)?;
            drop(conn);
            for gap in &gaps {
                println!(
                    "{:<18} {:>7} of {:>7} rows without a GUID",
                    gap.table, gap.missing, gap.total
                );
            }
            let missing = crate::ts_guids::total_missing(&gaps);
            if gaps.is_empty() {
                println!("This database predates Target Scheduler's GUID columns (schema 22); nothing to fill.");
            } else if missing == 0 {
                println!("Every row has a GUID.");
            } else if dry_run {
                println!("Dry run: {missing} rows would get a GUID.");
            } else {
                let outcome = crate::ts_guids::fill_database(path)?;
                if let Some(backup) = &outcome.backup {
                    println!("Copied the database to {}", backup.display());
                }
                println!(
                    "Gave {} rows a GUID.",
                    crate::ts_guids::total_missing(&outcome.filled)
                );
            }
        }
        Commands::UpdateGrade { id, status, reason } => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            update_grade(&conn, id, &status, reason)?;
        }
        Commands::ReadFits {
            path,
            verbose,
            format,
        } => {
            read_fits(&path, verbose, &format)?;
        }
        Commands::AnalyzeFits {
            path,
            project,
            target,
            format,
            detector,
            sensitivity,
            apply_stretch,
            compare_all,
            psf_type,
            scan,
            scan_detector,
            scan_sensitivity,
            scan_noise_reduction,
            hocus_focus_version,
            registry,
            verbose,
        } => {
            if scan {
                let conn = Connection::open_with_flags(
                    &cli.database,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
                )
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
                let rig = crate::commands::analyze_fits::scan_settings(
                    &scan_detector,
                    &scan_sensitivity,
                    &scan_noise_reduction,
                    &hocus_focus_version,
                )?;
                let mut settings = match registry {
                    Some(registry) => crate::db_registry::DbRegistry::load_or_init(
                        std::path::Path::new(&registry),
                    )?
                    .star_detection
                    .unwrap_or_default(),
                    None => Default::default(),
                };
                settings.default = rig;
                crate::commands::analyze_fits::analyze_as_scan(&conn, &path, &settings)?;
                return Ok(());
            }
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            analyze_fits_and_compare(
                &conn,
                &path,
                project,
                target,
                &format,
                &detector,
                &sensitivity,
                apply_stretch,
                compare_all,
                &psf_type,
                verbose,
            )?;
        }
        Commands::StackSnr {
            paths,
            order,
            json,
            csv,
            threads,
            weight_by_noise,
        } => {
            let options = crate::commands::stack_snr::StackSnrOptions {
                order: order.into(),
                json,
                csv,
                detector_threads: threads,
                weighting: if weight_by_noise {
                    crate::server::stack_preview::StackWeighting::Noise
                } else {
                    crate::server::stack_preview::StackWeighting::Equal
                },
            };
            crate::commands::stack_snr(&paths, &options)?;
        }

        Commands::ScreenFits {
            path,
            detector,
            format,
            min_score,
            dead_cell_rise,
            max_hfr,
            min_stars,
            ignore_satellites,
            threads,
            session_gap,
            regrade_db,
            dry_run,
            registry,
            cache_dir,
            annotate,
            verbose,
        } => {
            crate::debug::init_debug(verbose);
            let options = crate::commands::screen_fits::ScreenOptions {
                detector,
                format,
                min_score,
                dead_cell_rise,
                max_hfr,
                min_stars,
                ignore_satellites,
                threads,
                session_gap_minutes: session_gap,
                regrade_db,
                dry_run,
                registry,
                cache_dir,
                annotate_dir: annotate,
            };
            screen_fits(&path, &options)?;
        }
        Commands::StudioSources {
            server,
            db,
            token,
            project,
            target,
            channels,
            document,
            apply,
            output,
        } => {
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(crate::commands::studio_sources::studio_sources(
                crate::commands::studio_sources::StudioSourcesOptions {
                    server,
                    database: db,
                    token: studio_token(token, std::env::var("PSF_GUARD_TOKEN").ok()),
                    project_id: project,
                    target_id: target,
                    channels,
                    document: document.map(Into::into),
                    apply: apply.map(Into::into),
                    output: output.into(),
                },
            ))?;
        }
        Commands::StudioPrepare {
            sources,
            document,
            apply,
            output,
        } => {
            crate::commands::studio_sources::studio_prepare(
                crate::commands::studio_sources::StudioPrepareOptions {
                    sources: sources.into(),
                    apply: apply.map(Into::into),
                    document: document.map(Into::into),
                    output: output.into(),
                },
            )?;
        }
        Commands::StudioFiles {
            channels,
            document,
            apply,
            pointing,
            output,
        } => {
            crate::commands::studio_sources::studio_files(
                crate::commands::studio_sources::StudioFilesOptions {
                    channels,
                    apply: apply.map(Into::into),
                    document: document.map(Into::into),
                    pointing: pointing
                        .map(|text| {
                            let values = text
                                .split(',')
                                .map(|value| value.trim().parse::<f64>())
                                .collect::<Result<Vec<_>, _>>()?;
                            match values[..] {
                                [ra, dec, scale] => Ok((ra, dec, scale)),
                                _ => anyhow::bail!("--pointing takes three numbers: RA,DEC,SCALE"),
                            }
                        })
                        .transpose()?,
                    output: output.into(),
                },
            )?;
        }
        Commands::Studio {
            server,
            db,
            token,
            project,
            target,
            channels,
            mut files,
            unnamed,
            pointing,
            folder,
            name,
            app,
            no_open,
        } => {
            let pointing = pointing
                .map(|text| {
                    let values = text
                        .split(',')
                        .map(|value| value.trim().parse::<f64>())
                        .collect::<Result<Vec<_>, _>>()?;
                    match values[..] {
                        [ra, dec, scale] => Ok((ra, dec, scale)),
                        _ => anyhow::bail!("--pointing takes three numbers: RA,DEC,SCALE"),
                    }
                })
                .transpose()?;
            for file in unnamed {
                files.push(crate::commands::studio_sources::channel_and_file(&file)?);
            }
            let from = match (server, db, project, target) {
                (Some(server), Some(database), Some(project_id), Some(target_id)) => {
                    crate::commands::studio_sources::StudioFrom::Server {
                        server,
                        database,
                        token: studio_token(token, std::env::var("PSF_GUARD_TOKEN").ok()),
                        project_id,
                        target_id,
                        channels,
                    }
                }
                _ if !files.is_empty() => crate::commands::studio_sources::StudioFrom::Files {
                    channels: files,
                    pointing,
                },
                _ => anyhow::bail!(
                    "say where the stacks are: --server with --db, --project and --target, or --channel"
                ),
            };
            crate::commands::studio_sources::studio(
                crate::commands::studio_sources::StudioOptions {
                    from,
                    folder: folder.into(),
                    name,
                    app: app.map(Into::into),
                    open: !no_open,
                },
            )?;
        }
        Commands::StudioTools => {
            crate::commands::studio_sources::studio_tools()?;
        }
        Commands::StudioTool {
            input,
            tool,
            output,
            stars,
            cache,
            shifted,
        } => {
            crate::commands::studio_sources::studio_tool(
                crate::commands::studio_sources::StudioToolOptions {
                    input: input.into(),
                    tool,
                    output: output.into(),
                    stars: stars.map(Into::into),
                    cache: cache.into(),
                    shifted,
                },
            )?;
        }
        Commands::StudioStore {
            input,
            output,
            half_floats,
        } => {
            studio_store(&input, output, half_floats)?;
        }
        Commands::StretchToPng {
            fits_path,
            output,
            midtone_factor,
            shadow_clipping,
            logarithmic,
            invert,
        } => {
            stretch_to_png(
                &fits_path,
                output,
                midtone_factor,
                shadow_clipping,
                logarithmic,
                invert,
            )?;
        }
        Commands::AnnotateStars {
            fits_path,
            output,
            max_stars,
            detector,
            sensitivity,
            midtone_factor,
            shadow_clipping,
            annotation_color,
            psf_type,
            verbose,
        } => {
            annotate_stars(
                &fits_path,
                output,
                max_stars,
                &detector,
                &sensitivity,
                midtone_factor,
                shadow_clipping,
                &annotation_color,
                &psf_type,
                verbose,
            )?;
        }
        Commands::VisualizePsf {
            fits_path,
            output,
            star_index,
            psf_type,
            max_stars,
            selection_mode,
            sort_by,
            verbose,
        } => {
            use crate::commands::visualize_psf::visualize_psf_multi;

            // If a specific star index is requested, show just that one
            let num_stars = if star_index.is_some() { 1 } else { max_stars };

            visualize_psf_multi(
                &fits_path,
                output,
                num_stars,
                &psf_type,
                &sort_by,
                3, // Default to 3 columns
                &selection_mode,
                verbose,
            )?;
        }
        Commands::VisualizePsfMulti {
            fits_path,
            output,
            num_stars,
            psf_type,
            sort_by,
            grid_cols,
            selection_mode,
            verbose,
        } => {
            use crate::commands::visualize_psf::visualize_psf_multi;

            visualize_psf_multi(
                &fits_path,
                output,
                num_stars,
                &psf_type,
                &sort_by,
                grid_cols,
                &selection_mode,
                verbose,
            )?;
        }
        Commands::BenchmarkPsf {
            fits_path,
            runs,
            verbose,
        } => {
            benchmark_psf(&fits_path, runs, verbose)?;
        }
        Commands::BenchmarkDetection {
            manifest,
            output,
            structure,
            binning,
            keep_saturated,
            psf_type,
            runs,
            noise_reduction,
            preset,
            verbose,
        } => {
            crate::debug::init_debug(verbose);
            crate::commands::benchmark_detection::benchmark_detection(
                &manifest,
                &output,
                &structure,
                binning,
                keep_saturated,
                &psf_type,
                runs,
                noise_reduction,
                &preset,
            )?;
        }
        Commands::Sync { kind } => match kind {
            crate::cli::SyncKind::Remote {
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
            } => {
                use crate::commands::sync::{
                    print_remote_summary, resolve_db_path, sync_remote, RemoteDirection,
                    RemoteSyncOptions,
                };
                use crate::db_registry::DbRegistry;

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
                        None => {
                            DbRegistry::default_path().context("resolving default registry path")?
                        }
                    };
                    Some(DbRegistry::load_or_init(&registry_path).with_context(|| {
                        format!("loading registry at {}", registry_path.display())
                    })?)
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
                    stop: crate::concurrency::Stop::new(),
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
            }
            crate::cli::SyncKind::Grades {
                from,
                to,
                dry_run,
                status,
                project,
                target,
                registry,
                verbose,
            } => {
                use crate::commands::sync::{parse_status, sync_grades, SyncGradesOptions};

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
                    use crate::models::GradingStatus;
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
            }

            crate::cli::SyncKind::Pull {
                from,
                to,
                dry_run,
                no_image_data,
                project,
                registry,
                verbose,
            } => {
                use crate::commands::sync::{sync_pull, PullOptions, TableCounts};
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
                    crate::commands::sync::calibration_choice_line(&summary.calibration_choices)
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
            }

            crate::cli::SyncKind::Planning {
                from,
                to,
                dry_run,
                project,
                registry,
                verbose,
            } => {
                use crate::commands::sync::{sync_planning, PlanningOptions, TableCounts};

                let pair = open_sync_pair(&from, &to, registry.as_deref())?;
                let summary = sync_planning(
                    &pair.source,
                    &pair.destination,
                    &PlanningOptions {
                        dry_run,
                        project_filter: project,
                        // `--to` names a Target Scheduler file: a project the
                        // source deleted only loses its rows there.
                        destination: crate::commands::sync::SyncDestination::Scheduler,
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
                        label,
                        counts.inserted,
                        counts.updated,
                        counts.unchanged,
                        counts.skipped,
                        deleted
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
            }
        },
        Commands::Worker {
            server,
            config,
            tray,
            token,
            name,
            files,
            maps,
            work_dir,
            rc_astro,
            graxpert,
            onnxruntime,
            both_engines,
            work,
            slots,
        } => {
            use crate::commands::worker::{WorkerLaunch, WorkerSettings};
            let settings_path = || -> Result<std::path::PathBuf> {
                config
                    .clone()
                    .map(Into::into)
                    .map_or_else(WorkerSettings::default_path, Ok)
            };
            if tray {
                crate::commands::worker::run_tray(settings_path()?)?;
            } else if config.is_some() {
                crate::commands::worker::run(WorkerLaunch::Settings(settings_path()?))?;
            } else {
                crate::commands::worker::run(WorkerLaunch::Arguments(Box::new(
                    crate::commands::worker::WorkerArgs {
                        server: server.expect("clap requires --server"),
                        token,
                        name,
                        files,
                        maps,
                        work_dir,
                        rc_astro,
                        graxpert,
                        onnxruntime,
                        both_engines,
                        work,
                        slots,
                    },
                )))?;
            }
        }
        Commands::RcAstro { action } => {
            crate::commands::rc_astro::run(action)?;
        }
        Commands::NoiseModel { action } => {
            crate::commands::noise_model::run(action)?;
        }
        Commands::WorkerService { action } => {
            use crate::cli::WorkerServiceAction;
            use crate::commands::worker::{service, WorkerSettings};
            match action {
                WorkerServiceAction::Install {
                    config,
                    account,
                    virtual_account,
                    new_password,
                    password_stdin,
                } => {
                    let path = match config {
                        Some(config) => std::path::PathBuf::from(config),
                        None => WorkerSettings::default_path()?,
                    };
                    let options = service::InstallOptions {
                        run_as: match (virtual_account, account) {
                            (true, _) => service::RunAs::Virtual,
                            (false, Some(name)) => service::RunAs::Account(name),
                            (false, None) => service::RunAs::Installer,
                        },
                        password: if password_stdin {
                            service::Password::Stdin
                        } else if new_password {
                            service::Password::Again
                        } else {
                            service::Password::WhenChanged
                        },
                    };
                    let installed = service::install(&path, &options)?;
                    if let Some(replaced) = &installed.replaced {
                        println!(
                            "Moved the service from {replaced} to {}. Its task files were \
                             deleted; the server queues those tasks again.",
                            installed.account
                        );
                    }
                    if installed.deleted_virtual_profile {
                        println!("Deleted the profile of the old service account.");
                    }
                    if installed.granted_service_logon {
                        println!(
                            "Gave {} the right to log on as a service. Uninstalling the \
                             service removes it.",
                            installed.account
                        );
                    }
                    println!(
                        "The PSF Guard Worker service runs as {} with a copy of the settings \
                         in {}. After you change them, or update PSF Guard, run this command \
                         again.",
                        installed.account,
                        path.display()
                    );
                }
                WorkerServiceAction::Uninstall => {
                    service::uninstall()?;
                    println!("Stopped and removed the PSF Guard Worker service");
                }
                WorkerServiceAction::Run { config } => service::run(config.into())?,
            }
        }
        Commands::Users { action } => {
            crate::commands::users::manage_users(action)?;
        }
        Commands::Backup {
            destination,
            scope,
            include_secrets,
            dry_run,
            registry,
            config,
            director_meta,
        } => {
            crate::commands::backup::run(crate::commands::backup::BackupArgs {
                destination: destination.into(),
                scope,
                include_secrets,
                dry_run,
                registry: registry.map(Into::into),
                config: config.map(Into::into),
                director_meta: director_meta.map(Into::into),
            })?;
        }
        Commands::Calibration { action } => match action {
            crate::cli::CalibrationCommand::RepairDuplicates {
                db,
                dry_run,
                map_prefix,
            } => {
                crate::commands::calibration_repair::repair_duplicates(
                    Path::new(&db),
                    dry_run,
                    map_prefix.as_deref(),
                )?;
            }
        },
        Commands::FlatGroups {
            catalog,
            work,
            images,
            map_prefix,
            report,
            lights,
            fresh,
        } => {
            crate::commands::flat_groups::run(
                std::path::Path::new(&catalog),
                std::path::Path::new(&work),
                &images,
                &map_prefix,
                report.as_deref().map(std::path::Path::new),
                lights,
                fresh,
            )?;
        }
        Commands::SkyMaps { action } => {
            crate::commands::sky_maps::run(action)?;
        }
        Commands::Server {
            config,
            registry,
            database,
            image_dirs,
            static_dir,
            cache_dir,
            stack_dir,
            calibration_dir,
            port,
            host,
            pregenerate_screen,
            pregenerate_large,
            pregenerate_original,
            pregenerate_annotated,
            pregenerate_all,
            cache_expiry,
            allow_database_management,
            director_meta,
            allow_anonymous_access,
        } => {
            use crate::config::Config;
            use crate::db_registry::DbRegistry;
            use std::path::PathBuf;

            // 1) Resolve and load the database registry.
            let registry_path = match registry {
                Some(p) => PathBuf::from(p),
                None => DbRegistry::default_path().context("resolving default registry path")?,
            };
            let mut db_registry = DbRegistry::load_or_init(&registry_path)
                .with_context(|| format!("loading registry at {}", registry_path.display()))?;

            // 2) If the user passed a positional DB, register it (idempotent).
            if let Some(db_path) = database {
                if db_registry.find_by_path(&db_path).is_none() {
                    let name = PathBuf::from(&db_path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Database".to_string());
                    db_registry
                        .add(name, db_path.clone(), image_dirs.clone(), None)
                        .with_context(|| format!("registering {}", db_path))?;
                    db_registry.save(&registry_path).with_context(|| {
                        format!("saving registry to {}", registry_path.display())
                    })?;
                    eprintln!("Registered new database in {}", registry_path.display());
                } else if !image_dirs.is_empty() {
                    eprintln!(
                        "Database already registered; positional image dirs ignored \
                         (edit the registry to update them)"
                    );
                }
            }

            // 3) Load shared TOML config for port/cache_dir/pregeneration knobs.
            let server_config_path = config
                .as_ref()
                .map(|path| std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path)));
            let mut app_config = if let Some(config_path) = config {
                Config::from_file(&config_path)
                    .with_context(|| format!("Failed to load config file: {}", config_path))?
            } else {
                Config::default()
            };
            app_config.merge_with_cli(None, None, port, host, cache_dir);
            app_config.merge_storage_cli(stack_dir, calibration_dir);

            // We deliberately do NOT call app_config.validate() — the DB path
            // requirement no longer applies (DBs come from the registry).

            use crate::cli::PregenerationConfig;
            let pregeneration_config = if pregenerate_all
                || pregenerate_screen
                || pregenerate_large
                || pregenerate_original
                || pregenerate_annotated
            {
                PregenerationConfig::from_server_args(
                    pregenerate_screen,
                    pregenerate_large,
                    pregenerate_original,
                    pregenerate_annotated,
                    pregenerate_all,
                    &cache_expiry,
                )?
            } else {
                PregenerationConfig::from_config(app_config.get_pregeneration())
            };

            let server_host = app_config.get_host();
            let server_port = app_config.get_port();
            let worker_policy = app_config.get_worker_policy();
            let preview_encoding = app_config.server.preview_encoding()?;
            let preview_color_default = app_config.server.preview_color();
            let site_banner = app_config.get_site_banner()?;
            let forecasts = app_config.get_forecasts()?;
            let auth_registry_path =
                crate::auth_registry::AuthRegistry::path_for_database_registry(&registry_path);
            let auth_registry = crate::auth_registry::AuthRegistry::load(&auth_registry_path)
                .with_context(|| {
                    format!(
                        "loading browser users from {}",
                        auth_registry_path.display()
                    )
                })?;
            let server_auth = crate::server::auth::ServerAuth::from_sources(
                app_config.server.auth.as_ref(),
                &auth_registry,
                server_port,
            )?;
            // Open the configured databases for remote sync and image upload.
            // This edits the in-memory list only — the registry on disk keeps
            // whatever the desktop Settings panel put there.
            let mut databases = db_registry.databases.clone();
            let remote_access = crate::config::apply_remote_access(
                &mut databases,
                &app_config.remote_sync,
                &app_config.remote_upload,
            )?;
            if !remote_access.is_empty() {
                eprintln!("Remote access enabled for: {}", remote_access.join(", "));
            }
            let astrometry_config = db_registry.astrometry.clone();

            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async {
                crate::server::run_server_with_config(crate::server::ServerConfig {
                    databases,
                    static_dir,
                    storage: app_config.storage_config(),
                    host: server_host,
                    port: server_port,
                    pregeneration_config,
                    registry_path: Some(registry_path),
                    allow_database_management,
                    director_meta,
                    allow_anonymous_access,
                    site_banner,
                    auth: server_auth,
                    worker_policy,
                    preview_encoding,
                    preview_color_default,
                    keep_failed_uploads: app_config.server.keep_failed_uploads(),
                    forecasts,
                    astrometry_config,
                    shutdown: None,
                    config_path: server_config_path,
                })
                .await
            })?;
        }
    }

    Ok(())
}

/// The registry and the entry a reject-removal command names.
fn removal_entry(
    registry: Option<String>,
    db: &str,
) -> Result<(std::path::PathBuf, crate::db_registry::DbEntry)> {
    use crate::db_registry::DbRegistry;
    let registry_path = match registry {
        Some(path) => std::path::PathBuf::from(path),
        None => DbRegistry::default_path().context("resolving default registry path")?,
    };
    let db_registry = DbRegistry::load_or_init(&registry_path)
        .with_context(|| format!("loading registry at {}", registry_path.display()))?;
    let entry = db_registry.find(db).cloned().ok_or_else(|| {
        anyhow::anyhow!(
            "No database with slug '{}' in {}.",
            db,
            registry_path.display()
        )
    })?;
    Ok((registry_path, entry))
}

/// GUIDs of the projects a Director plan links, lower case, from the
/// Director store beside the registry; none when there is no store.
fn planned_project_guids(registry: &std::path::Path) -> Result<std::collections::BTreeSet<String>> {
    let path = crate::server::director::default_meta_path(registry);
    if !path.exists() {
        return Ok(Default::default());
    }
    let store = psf_guard_director_meta::MetaStore::open_reader(&path)
        .with_context(|| format!("reading the Director store at {}", path.display()))?;
    store
        .linked_source_project_guids()
        .with_context(|| format!("reading Director plans from {}", path.display()))
}

/// Frames a collaboration capture or report names, from the Director store
/// beside the registry; none when there is no store.
fn reported_image_guids(registry: &std::path::Path) -> Result<std::collections::BTreeSet<String>> {
    let path = crate::server::director::default_meta_path(registry);
    if !path.exists() {
        return Ok(Default::default());
    }
    let store = psf_guard_director_meta::MetaStore::open_reader(&path)
        .with_context(|| format!("reading the Director store at {}", path.display()))?;
    store
        .reported_image_guids()
        .with_context(|| format!("reading collaboration reports from {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::studio_token;

    #[test]
    fn studio_takes_the_token_argument_before_the_environment() {
        let some = |value: &str| Some(value.to_string());
        assert_eq!(
            studio_token(some(" psfg_arg "), some("psfg_env")),
            some("psfg_arg")
        );
        assert_eq!(
            studio_token(some("  "), some(" psfg_env ")),
            some("psfg_env")
        );
        assert_eq!(studio_token(None, some("psfg_env")), some("psfg_env"));
        assert_eq!(studio_token(some("psfg_arg"), some("  ")), some("psfg_arg"));
        assert_eq!(studio_token(some("psfg_arg"), None), some("psfg_arg"));
        assert_eq!(studio_token(None, None), None);
    }
}
