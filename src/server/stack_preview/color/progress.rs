//! A composition's progress: the phases a job reports, and the tracker that
//! records them while it runs.

use super::{
    StackColorPhaseProgress, StackColorProcessing, StackColorProgress, StackColorProgressPhase,
    StackColorProgressState,
};
use crate::server::state::AppState;
use psf_studio_core::color::StackColorRole;
use std::sync::Arc;

pub(super) fn color_progress(
    channel_count: usize,
    processing: Option<&StackColorProcessing>,
) -> StackColorProgress {
    let input_stages = processing
        .map(|processing| {
            processing
                .input_stretches
                .values()
                .map(Vec::len)
                .sum::<usize>()
        })
        .unwrap_or(0);
    let output_stages = processing
        .map(|processing| processing.output_stretches.len())
        .unwrap_or(0);
    let deconvolution_units = processing
        .map(|processing| processing.input_deconvolutions.len())
        .unwrap_or(0);
    // One unit per RC-Astro step: a tool runs for minutes where most units
    // take seconds, so a channel's chain counts as its length.
    let rc_astro_units = processing
        .map(|processing| {
            processing
                .input_rc_astro
                .values()
                .map(|config| config.steps.len())
                .sum::<usize>()
        })
        .unwrap_or(0);
    let color_rc_astro_units = processing
        .and_then(|processing| processing.color_rc_astro.as_ref())
        .map(|config| config.steps.len())
        .unwrap_or(0);
    let background_units = if processing
        .and_then(|processing| processing.background_extraction.as_ref())
        .is_some()
    {
        channel_count.saturating_mul(2)
    } else {
        channel_count
    };
    // In the order they run: the tools work on each channel's own stack,
    // before background extraction and alignment.
    let definitions = [
        (
            StackColorProgressPhase::LoadingSources,
            "Loading source stacks",
            channel_count,
        ),
        (
            StackColorProgressPhase::JoiningComet,
            "Joining the comet and the stars",
            0,
        ),
        (
            StackColorProgressPhase::RegisteringSources,
            "Registering source stacks",
            channel_count,
        ),
        (
            StackColorProgressPhase::DeconvolvingInputs,
            "Deconvolving channel stacks",
            deconvolution_units,
        ),
        (
            StackColorProgressPhase::RcAstroInputs,
            "Processing channel stacks with RC-Astro",
            rc_astro_units,
        ),
        (
            StackColorProgressPhase::BackgroundPreparation,
            "Background preparation",
            background_units,
        ),
        (
            StackColorProgressPhase::AligningSources,
            "Aligning channels to the reference",
            channel_count.saturating_sub(1),
        ),
        (
            StackColorProgressPhase::NormalizingInputs,
            "Normalizing input channels",
            channel_count,
        ),
        (
            StackColorProgressPhase::MeasuringContinuum,
            "Measuring continuum",
            processing
                .and_then(|p| p.emission.as_ref())
                .map_or(0, |p| p.lines.len()),
        ),
        (
            StackColorProgressPhase::SubtractingContinuum,
            "Subtracting continuum",
            processing
                .and_then(|p| p.emission.as_ref())
                .map_or(0, |p| p.lines.len()),
        ),
        (
            StackColorProgressPhase::RcAstroColor,
            "Processing the color channels with RC-Astro",
            color_rc_astro_units,
        ),
        (
            StackColorProgressPhase::CalibratingColor,
            "Color calibration",
            1,
        ),
        (
            StackColorProgressPhase::SeparatingStars,
            "Separating stars for narrowband color",
            0,
        ),
        (
            StackColorProgressPhase::StretchingInputs,
            "Applying input stretch stages",
            input_stages,
        ),
        (
            StackColorProgressPhase::BalancingNarrowband,
            "Balancing narrowband channels",
            processing
                .and_then(|p| p.narrowband.as_ref())
                .and_then(|p| p.balance.as_ref())
                .map_or(0, |_| 1),
        ),
        (
            StackColorProgressPhase::ComposingColor,
            "Composing color",
            1,
        ),
        (
            StackColorProgressPhase::StretchingOutput,
            "Applying output stretch stages",
            output_stages,
        ),
        (StackColorProgressPhase::WritingFits, "Writing FITS", 1),
        (
            StackColorProgressPhase::RenderingOriginal,
            "Rendering full-size preview",
            1,
        ),
        (
            StackColorProgressPhase::RenderingScreen,
            "Rendering screen preview",
            1,
        ),
        (
            StackColorProgressPhase::PublishingArtifacts,
            "Publishing cached artifacts",
            1,
        ),
    ];
    let phases = definitions
        .into_iter()
        .map(|(phase, label, total_units)| StackColorPhaseProgress {
            phase,
            label: label.into(),
            state: StackColorProgressState::Pending,
            completed_units: 0,
            total_units,
        })
        .collect::<Vec<_>>();
    StackColorProgress {
        total_units: phases.iter().map(|phase| phase.total_units).sum(),
        phases,
        ..StackColorProgress::default()
    }
}

pub(super) struct ColorProgressTracker<'a> {
    pub(super) state: &'a Arc<AppState>,
    pub(super) job_id: &'a str,
}

impl ColorProgressTracker<'_> {
    pub(super) fn begin(
        &self,
        phase: StackColorProgressPhase,
        label: impl Into<String>,
        role: Option<StackColorRole>,
        stage: Option<(usize, usize)>,
    ) {
        let label = label.into();
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.phase = label.clone();
                job.progress.active_phase = Some(phase);
                job.progress.current_role = role;
                job.progress.current_stage = stage.map(|(index, _)| index);
                job.progress.stage_count = stage.map(|(_, count)| count);
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == phase)
                {
                    entry.label = label;
                    entry.state = StackColorProgressState::Running;
                }
            });
    }

    pub(super) fn advance(&self, phase: StackColorProgressPhase, units: usize) {
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.progress.partial_units = 0.0;
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == phase)
                {
                    let remaining = entry.total_units.saturating_sub(entry.completed_units);
                    let increment = units.min(remaining);
                    entry.completed_units += increment;
                    job.progress.completed_units += increment;
                }
            });
    }

    pub(super) fn finish(&self, phase: StackColorProgressPhase) {
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.progress.partial_units = 0.0;
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == phase)
                {
                    let remaining = entry.total_units.saturating_sub(entry.completed_units);
                    entry.completed_units = entry.total_units;
                    entry.state = StackColorProgressState::Completed;
                    job.progress.completed_units += remaining;
                }
            });
    }

    pub(super) fn skip(&self, phase: StackColorProgressPhase, label: impl Into<String>) {
        let label = label.into();
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.progress.partial_units = 0.0;
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == phase)
                {
                    let remaining = entry.total_units.saturating_sub(entry.completed_units);
                    entry.label = label.clone();
                    entry.completed_units = entry.total_units;
                    entry.state = StackColorProgressState::Skipped;
                    job.progress.completed_units += remaining;
                }
            });
    }

    pub(super) fn reuse(&self, phase: StackColorProgressPhase, label: impl Into<String>) {
        let label = label.into();
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.progress.partial_units = 0.0;
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == phase)
                {
                    let remaining = entry.total_units.saturating_sub(entry.completed_units);
                    entry.label = label.clone();
                    entry.completed_units = entry.total_units;
                    entry.state = StackColorProgressState::Reused;
                    job.progress.completed_units += remaining;
                }
            });
    }

    /// The share of the next `units` units already done, for work that
    /// reports its own progress.
    pub(super) fn partial(&self, units: usize, fraction: f32) {
        let done = f64::from(fraction.clamp(0.0, 1.0)) * units as f64;
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                job.progress.partial_units = done;
            });
    }

    pub(super) fn fail_active(&self) {
        self.state
            .jobs
            .stack_previews
            .update_color(self.job_id, |job| {
                let Some(active) = job.progress.active_phase else {
                    return;
                };
                if let Some(entry) = job
                    .progress
                    .phases
                    .iter_mut()
                    .find(|entry| entry.phase == active)
                {
                    entry.state = StackColorProgressState::Failed;
                }
            });
    }
}

pub(super) fn render_progress_phase(
    phase: super::super::stretch::StackPreviewRenderPhase,
) -> StackColorProgressPhase {
    match phase {
        super::super::stretch::StackPreviewRenderPhase::Original => {
            StackColorProgressPhase::RenderingOriginal
        }
        super::super::stretch::StackPreviewRenderPhase::Screen => {
            StackColorProgressPhase::RenderingScreen
        }
    }
}

pub(super) fn render_progress_label(
    phase: super::super::stretch::StackPreviewRenderPhase,
) -> &'static str {
    match phase {
        super::super::stretch::StackPreviewRenderPhase::Original => "Rendering full-size preview",
        super::super::stretch::StackPreviewRenderPhase::Screen => "Rendering screen preview",
    }
}

#[cfg(test)]
mod tests;
