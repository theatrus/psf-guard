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

mod analysis;
mod catalog;
mod rejects;
mod server;
mod studio;
mod sync;

use analysis::{run_analyze_fits, run_screen_fits, run_visualize_psf};
use catalog::{
    run_astrobin_csv, run_create_db, run_export, run_fill_guids, run_import,
    run_merge_imported_copies, run_merge_renamed_lights, run_remove_imported,
};
use rejects::{
    run_empty_reject_trash, run_filter_rejected, run_list_removed, run_move_rejects,
    run_purge_removed, run_remove_rejects, run_restore_rejects, run_restore_removed,
};
use server::{run_server, run_worker, run_worker_service};
use studio::{run_studio, run_studio_files, run_studio_sources};
use sync::run_sync;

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

/// The options given before the command's name.
struct GlobalArgs {
    database: String,
}

pub fn main() -> Result<()> {
    let Cli { database, command } = Cli::parse();
    let cli = GlobalArgs { database };

    match command {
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
        Commands::AstrobinCsv(args) => run_astrobin_csv(args)?,
        Commands::ListProjects => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            list_projects(&conn)?;
        }
        Commands::RemoveImported {
            db,
            dry_run,
            registry,
        } => run_remove_imported(db, dry_run, registry)?,
        Commands::Export(args) => run_export(args)?,
        Commands::CreateDb(args) => run_create_db(args)?,
        Commands::Import(args) => run_import(args)?,
        Commands::ListTargets { project } => {
            let conn = Connection::open(&cli.database)
                .with_context(|| format!("Failed to open database: {}", cli.database))?;
            list_targets(&conn, &project)?;
        }
        Commands::MoveRejects(args) => run_move_rejects(args)?,
        Commands::RestoreRejects(args) => run_restore_rejects(args)?,
        Commands::RemoveRejects(args) => run_remove_rejects(args)?,
        Commands::MergeRenamedLights(args) => run_merge_renamed_lights(args)?,
        Commands::MergeImportedCopies(args) => run_merge_imported_copies(args)?,
        Commands::RestoreRemoved(args) => run_restore_removed(args)?,
        Commands::ListRemoved { db, registry } => run_list_removed(db, registry)?,
        Commands::PurgeRemoved {
            db,
            batch,
            registry,
        } => run_purge_removed(db, batch, registry)?,
        Commands::EmptyRejectTrash { db, registry } => run_empty_reject_trash(db, registry)?,
        Commands::FilterRejected(args) => run_filter_rejected(args)?,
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
        Commands::FillGuids { dry_run } => run_fill_guids(&cli, dry_run)?,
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
        Commands::AnalyzeFits(args) => run_analyze_fits(&cli, args)?,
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

        Commands::ScreenFits(args) => run_screen_fits(args)?,
        Commands::StudioSources(args) => run_studio_sources(args)?,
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
        Commands::StudioFiles(args) => run_studio_files(args)?,
        Commands::Studio(args) => run_studio(args)?,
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
                &crate::commands::annotate_stars::AnnotateOptions {
                    max_stars,
                    detector: &detector,
                    sensitivity: &sensitivity,
                    midtone_factor,
                    shadow_clipping,
                    annotation_color: &annotation_color,
                    psf_type: &psf_type,
                    verbose,
                },
            )?;
        }
        Commands::VisualizePsf(args) => run_visualize_psf(args)?,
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
                &crate::commands::visualize_psf::PsfGrid {
                    num_stars,
                    psf_type: &psf_type,
                    sort_by: &sort_by,
                    grid_cols,
                    selection_mode: &selection_mode,
                },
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
                &crate::commands::benchmark_detection::BenchmarkOptions {
                    structure: &structure,
                    binning,
                    keep_saturated,
                    psf_type: &psf_type,
                    runs,
                    noise_reduction,
                    preset: &preset,
                },
            )?;
        }
        Commands::Sync { kind } => run_sync(kind)?,
        Commands::Worker(args) => run_worker(args)?,
        Commands::RcAstro { action } => {
            crate::commands::rc_astro::run(action)?;
        }
        Commands::NoiseModel { action } => {
            crate::commands::noise_model::run(action)?;
        }
        Commands::WorkerService { action } => run_worker_service(action)?,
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
        Commands::Server(args) => run_server(args)?,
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
