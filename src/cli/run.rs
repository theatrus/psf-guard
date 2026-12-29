use anyhow::{Context, Result};
use clap::Parser;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

use crate::cli::args::{Cli, Commands};
use psf_guard_core::commands::{
    analyze_fits_and_compare, annotate_stars, benchmark_psf, dump_grading_results, list_projects,
    list_targets, read_fits, regrade_images, show_images, stretch_to_png, studio_store,
    update_grade,
};
use psf_guard_frames::commands::filter_rejected::filter_rejected_files;
use psf_guard_import::commands::screen_fits::screen_fits;

mod analysis;
mod catalog;
mod rejects;
mod server;
mod studio;
pub mod studio_sources;
mod sync;

use analysis::{
    run_analyze_fits, run_annotate_stars, run_benchmark_detection, run_screen_fits, run_stack_snr,
    run_stretch_to_png, run_visualize_psf, run_visualize_psf_multi,
};
use catalog::{
    run_astrobin_csv, run_create_db, run_dump_grading, run_export, run_fill_guids, run_import,
    run_list_projects, run_list_targets, run_merge_imported_copies, run_merge_renamed_lights,
    run_regrade, run_remove_imported, run_show_images, run_update_grade,
};
use rejects::{
    run_empty_reject_trash, run_filter_rejected, run_list_removed, run_move_rejects,
    run_purge_removed, run_remove_rejects, run_restore_rejects, run_restore_removed,
};
use server::{
    run_backup, run_calibration, run_flat_groups, run_server, run_worker, run_worker_service,
};
use studio::{
    run_studio, run_studio_files, run_studio_prepare, run_studio_sources, run_studio_tool,
};
use sync::run_sync;

/// The options given before the command's name.
struct GlobalArgs {
    database: String,
}

pub fn main() -> Result<()> {
    let Cli { database, command } = Cli::parse();
    let cli = GlobalArgs { database };

    match command {
        Commands::Query(args) => catalog::run_query(args)?,
        Commands::DumpGrading(args) => run_dump_grading(&cli, args)?,
        Commands::AstrobinCsv(args) => run_astrobin_csv(args)?,
        Commands::ListProjects => run_list_projects(&cli)?,
        Commands::RemoveImported {
            db,
            dry_run,
            registry,
        } => run_remove_imported(db, dry_run, registry)?,
        Commands::Export(args) => run_export(args)?,
        Commands::CreateDb(args) => run_create_db(args)?,
        Commands::Import(args) => run_import(args)?,
        Commands::ListTargets { project } => run_list_targets(&cli, &project)?,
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
        Commands::Regrade(args) => run_regrade(args)?,
        Commands::ShowImages { ids } => run_show_images(&cli, &ids)?,
        Commands::FillGuids { dry_run } => run_fill_guids(&cli, dry_run)?,
        Commands::UpdateGrade { id, status, reason } => {
            run_update_grade(&cli, id, &status, reason)?
        }
        Commands::ReadFits {
            path,
            verbose,
            format,
        } => read_fits(&path, verbose, &format)?,
        Commands::AnalyzeFits(args) => run_analyze_fits(&cli, args)?,
        Commands::StackSnr(args) => run_stack_snr(args)?,
        Commands::ScreenFits(args) => run_screen_fits(args)?,
        Commands::StudioSources(args) => run_studio_sources(args)?,
        Commands::StudioPrepare(args) => run_studio_prepare(args)?,
        Commands::StudioFiles(args) => run_studio_files(args)?,
        Commands::Studio(args) => run_studio(args)?,
        Commands::StudioTools => studio_sources::studio_tools()?,
        Commands::StudioTool(args) => run_studio_tool(args)?,
        Commands::StudioStore {
            input,
            output,
            half_floats,
        } => studio_store(&input, output, half_floats)?,
        Commands::StretchToPng(args) => run_stretch_to_png(args)?,
        Commands::AnnotateStars(args) => run_annotate_stars(args)?,
        Commands::VisualizePsf(args) => run_visualize_psf(args)?,
        Commands::VisualizePsfMulti(args) => run_visualize_psf_multi(args)?,
        Commands::BenchmarkPsf {
            fits_path,
            runs,
            verbose,
        } => benchmark_psf(&fits_path, runs, verbose)?,
        Commands::BenchmarkDetection(args) => run_benchmark_detection(args)?,
        Commands::Sync { kind } => run_sync(kind)?,
        Commands::Worker(args) => run_worker(args)?,
        Commands::RcAstro { action } => psf_guard_workers::commands::rc_astro::run(action)?,
        Commands::NoiseModel { action } => psf_guard_workers::commands::noise_model::run(action)?,
        Commands::WorkerService { action } => run_worker_service(action)?,
        Commands::Users { action } => psf_guard_core::commands::users::manage_users(action)?,
        Commands::Backup(args) => run_backup(args)?,
        Commands::Calibration { action } => run_calibration(action)?,
        Commands::FlatGroups(args) => run_flat_groups(args)?,
        Commands::SkyMaps { action } => psf_guard_core::commands::sky_maps::run(action)?,
        Commands::Server(args) => run_server(args)?,
    }

    Ok(())
}
