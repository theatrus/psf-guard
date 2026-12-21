//! Commands that measure, screen, stretch and draw frames, and the
//! benchmarks.

use super::*;
use crate::cli::args::{
    AnalyzeFitsArgs, AnnotateStarsArgs, BenchmarkDetectionArgs, ScreenFitsArgs, StackSnrArgs,
    StretchToPngArgs, VisualizePsfArgs, VisualizePsfMultiArgs,
};

/// Runs `psf-guard analyze-fits`.
pub(super) fn run_analyze_fits(cli: &GlobalArgs, args: AnalyzeFitsArgs) -> Result<()> {
    let AnalyzeFitsArgs {
        path,
        // The project and target filters and --verbose change nothing
        // here yet.
        project: _,
        target: _,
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
        verbose: _,
    } = args;
    if scan {
        let conn = Connection::open_with_flags(
            &cli.database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .with_context(|| format!("Failed to open database: {}", cli.database))?;
        let rig = psf_guard_core::commands::analyze_fits::scan_settings(
            &scan_detector,
            &scan_sensitivity,
            &scan_noise_reduction,
            &hocus_focus_version,
        )?;
        let mut settings = match registry {
            Some(registry) => psf_guard_core::db_registry::DbRegistry::load_or_init(
                std::path::Path::new(&registry),
            )?
            .star_detection
            .unwrap_or_default(),
            None => Default::default(),
        };
        settings.default = rig;
        psf_guard_core::commands::analyze_fits::analyze_as_scan(&conn, &path, &settings)?;
        return Ok(());
    }
    let conn = Connection::open(&cli.database)
        .with_context(|| format!("Failed to open database: {}", cli.database))?;
    analyze_fits_and_compare(
        &conn,
        &path,
        &psf_guard_core::commands::analyze_fits::AnalyzeOptions {
            format: &format,
            detector: &detector,
            sensitivity: &sensitivity,
            apply_stretch,
            compare_all,
            psf_type: &psf_type,
        },
    )?;
    Ok(())
}

/// Runs `psf-guard screen-fits`.
pub(super) fn run_screen_fits(args: ScreenFitsArgs) -> Result<()> {
    let ScreenFitsArgs {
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
    } = args;
    psf_guard_core::debug::init_debug(verbose);
    let options = psf_guard_import::commands::screen_fits::ScreenOptions {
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
    Ok(())
}

/// Runs `psf-guard visualize-psf`.
pub(super) fn run_visualize_psf(args: VisualizePsfArgs) -> Result<()> {
    let VisualizePsfArgs {
        fits_path,
        output,
        star_index,
        psf_type,
        max_stars,
        selection_mode,
        sort_by,
        verbose,
    } = args;
    use psf_guard_core::commands::visualize_psf::visualize_psf_multi;

    // If a specific star index is requested, show just that one
    let num_stars = if star_index.is_some() { 1 } else { max_stars };

    visualize_psf_multi(
        &fits_path,
        output,
        &psf_guard_core::commands::visualize_psf::PsfGrid {
            num_stars,
            psf_type: &psf_type,
            sort_by: &sort_by,
            grid_cols: 3,
            selection_mode: &selection_mode,
        },
        verbose,
    )?;
    Ok(())
}

/// Runs `psf-guard stack-snr`.
pub(super) fn run_stack_snr(args: StackSnrArgs) -> Result<()> {
    let StackSnrArgs {
        paths,
        order,
        json,
        csv,
        threads,
        weight_by_noise,
    } = args;
    let options = psf_guard_core::commands::stack_snr::StackSnrOptions {
        order: order.into(),
        json,
        csv,
        detector_threads: threads,
        weighting: if weight_by_noise {
            psf_stacking::stacking::StackWeighting::Noise
        } else {
            psf_stacking::stacking::StackWeighting::Equal
        },
    };
    psf_guard_core::commands::stack_snr(&paths, &options)
}

/// Runs `psf-guard stretch-to-png`.
pub(super) fn run_stretch_to_png(args: StretchToPngArgs) -> Result<()> {
    let StretchToPngArgs {
        fits_path,
        output,
        midtone_factor,
        shadow_clipping,
        logarithmic,
        invert,
    } = args;
    stretch_to_png(
        &fits_path,
        output,
        midtone_factor,
        shadow_clipping,
        logarithmic,
        invert,
    )
}

/// Runs `psf-guard annotate-stars`.
pub(super) fn run_annotate_stars(args: AnnotateStarsArgs) -> Result<()> {
    let AnnotateStarsArgs {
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
    } = args;
    annotate_stars(
        &fits_path,
        output,
        &psf_guard_core::commands::annotate_stars::AnnotateOptions {
            max_stars,
            detector: &detector,
            sensitivity: &sensitivity,
            midtone_factor,
            shadow_clipping,
            annotation_color: &annotation_color,
            psf_type: &psf_type,
            verbose,
        },
    )
}

/// Runs `psf-guard visualize-psf-multi`.
pub(super) fn run_visualize_psf_multi(args: VisualizePsfMultiArgs) -> Result<()> {
    use psf_guard_core::commands::visualize_psf::visualize_psf_multi;

    let VisualizePsfMultiArgs {
        fits_path,
        output,
        num_stars,
        psf_type,
        sort_by,
        grid_cols,
        selection_mode,
        verbose,
    } = args;
    visualize_psf_multi(
        &fits_path,
        output,
        &psf_guard_core::commands::visualize_psf::PsfGrid {
            num_stars,
            psf_type: &psf_type,
            sort_by: &sort_by,
            grid_cols,
            selection_mode: &selection_mode,
        },
        verbose,
    )
}

/// Runs `psf-guard benchmark-detection`.
pub(super) fn run_benchmark_detection(args: BenchmarkDetectionArgs) -> Result<()> {
    let BenchmarkDetectionArgs {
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
    } = args;
    psf_guard_core::debug::init_debug(verbose);
    psf_guard_core::commands::benchmark_detection::benchmark_detection(
        &manifest,
        &output,
        &psf_guard_core::commands::benchmark_detection::BenchmarkOptions {
            structure: &structure,
            binning,
            keep_saturated,
            psf_type: &psf_type,
            runs,
            noise_reduction,
            preset: &preset,
        },
    )
}
