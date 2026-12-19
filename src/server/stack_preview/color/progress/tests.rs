//! Tests of a composition's progress and how the job line reports it.

use super::*;
use crate::server::stack_preview::color::tests::*;
use crate::server::stack_preview::color::*;
use crate::server::stack_preview::StackPreviewManager;
use crate::server::state::AppState;
use seiza_background::{BackgroundConfig, CorrectionMode};

#[test]
fn the_job_line_hears_what_a_running_color_job_does_and_how_far_its_tool_got() {
    let mut job = running_color_job(&"c".repeat(64), StackJobState::Running);
    job.phase = "H-alpha: BlurXTerminator (42%)".into();
    job.progress.completed_units = 5;
    job.progress.total_units = 20;
    job.progress.partial_units = 0.84;
    let entry = crate::server::stack_preview::color_activity(&job);
    assert_eq!(
        entry.progress_label.as_deref(),
        Some("H-alpha: BlurXTerminator (42%)")
    );
    assert_eq!((entry.processed_units, entry.total_units), (584, 2000));
    // Between phases it still says what it is, never a bare count.
    job.phase.clear();
    assert_eq!(
        crate::server::stack_preview::color_activity(&job)
            .progress_label
            .as_deref(),
        Some("Composing color")
    );
    // Queued, it says nothing of its own; the line says it waits.
    job.state = StackJobState::Queued;
    assert_eq!(
        crate::server::stack_preview::color_activity(&job).progress_label,
        None
    );
}

#[test]
fn active_reports_running_color_jobs_by_phase_units() {
    let manager = StackPreviewManager::<AppState>::new();
    assert!(manager.insert_color(running_color_job("color-running", StackJobState::Running)));
    assert!(manager.insert_color(running_color_job(
        "color-finished",
        StackJobState::Completed
    )));

    let active = manager.active();
    assert_eq!(active.len(), 1);
    let entry = &active[0];
    assert_eq!(
        entry.kind,
        crate::server::stack_preview::StackActivityKind::Color
    );
    assert_eq!(entry.job_id, "color-running");
    assert_eq!(entry.database_id, "db-test");
    assert_eq!(entry.project_id, 7);
    assert_eq!(entry.label, "Color target · SHO");
    assert_eq!(entry.detail, "Registering source channels");
    // In hundredths of a unit, so a tool's own progress can move it.
    assert_eq!(entry.processed_units, 400);
    assert_eq!(entry.total_units, color_progress(3, None).total_units * 100);
}

#[test]
fn active_falls_back_to_channel_counts_without_phase_units() {
    let manager = StackPreviewManager::<AppState>::new();
    let mut job = running_color_job("color-legacy", StackJobState::Running);
    job.progress = StackColorProgress::default();
    job.phase = String::new();
    assert!(manager.insert_color(job));

    let active = manager.active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].detail, "Composing color");
    assert_eq!(active[0].processed_units, 1);
    assert_eq!(active[0].total_units, 3);
}

#[test]
fn progress_ledger_accounts_for_every_pipeline_phase() {
    let processing = StackColorProcessing {
        emission: None,
        narrowband: None,
        input_processing: ColorInputProcessing::Own,
        background_extraction: Some(StackBackgroundExtraction {
            config: BackgroundConfig::default(),
            correction_mode: CorrectionMode::Subtract,
            strength: 1.0,
            protect_catalog_emission: true,
        }),
        input_deconvolutions: BTreeMap::from([(
            StackColorRole::Red,
            seiza_deconvolution::DeconvolutionConfig::conservative(3.1),
        )]),
        input_rc_astro: BTreeMap::new(),
        color_rc_astro: None,
        input_stretches: BTreeMap::from([
            (
                StackColorRole::Red,
                vec![crate::server::stack_preview::stretch::StackStretchRequest {
                    model: seiza_stretch::StretchModel::Identity,
                    color_strategy: seiza_stretch::ColorStrategy::Linked,
                }],
            ),
            (
                StackColorRole::Green,
                vec![
                    crate::server::stack_preview::stretch::StackStretchRequest {
                        model: seiza_stretch::StretchModel::Identity,
                        color_strategy: seiza_stretch::ColorStrategy::Linked,
                    },
                    crate::server::stack_preview::stretch::StackStretchRequest {
                        model: seiza_stretch::StretchModel::Identity,
                        color_strategy: seiza_stretch::ColorStrategy::Linked,
                    },
                ],
            ),
        ]),
        output_stretches: vec![crate::server::stack_preview::stretch::StackStretchRequest {
            model: seiza_stretch::StretchModel::Identity,
            color_strategy: seiza_stretch::ColorStrategy::Linked,
        }],
        color_calibration: Some(StackColorCalibration::default()),
    };

    let progress = color_progress(3, Some(&processing));

    assert_eq!(progress.phases.len(), 21);
    // Aligning resamples the two channels that are not the reference.
    assert_eq!(progress.total_units, 28);
    // A comet picture joins each channel's stacks first. The tools run
    // on each channel's own stack, before background extraction and
    // alignment.
    let order: Vec<_> = progress.phases.iter().map(|phase| phase.phase).collect();
    assert_eq!(
        order[..8],
        [
            StackColorProgressPhase::LoadingSources,
            StackColorProgressPhase::JoiningComet,
            StackColorProgressPhase::RegisteringSources,
            StackColorProgressPhase::DeconvolvingInputs,
            StackColorProgressPhase::RcAstroInputs,
            StackColorProgressPhase::BackgroundPreparation,
            StackColorProgressPhase::AligningSources,
            StackColorProgressPhase::NormalizingInputs,
        ]
    );
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::CalibratingColor && phase.total_units == 1
    }));
    assert_eq!(
        progress
            .phases
            .iter()
            .find(|phase| phase.phase == StackColorProgressPhase::StretchingInputs)
            .unwrap()
            .total_units,
        3
    );
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::BackgroundPreparation && phase.total_units == 6
    }));
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::DeconvolvingInputs && phase.total_units == 1
    }));
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::RenderingOriginal && phase.total_units == 1
    }));
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::RenderingScreen && phase.total_units == 1
    }));
    assert!(progress.phases.iter().any(|phase| {
        phase.phase == StackColorProgressPhase::PublishingArtifacts && phase.total_units == 1
    }));
}
