//! Starting values measured from the picture: a new step whose start
//! depends on what reaches it, such as a Black point placed below the sky
//! of its input.
//!
//! The step is added with settings that change nothing
//! ([`settings_while_measured`]), and the canvas samples the step's place,
//! which is then its input. When that sampling comes in, the step is given
//! the settings [`measured_settings`] takes from it, or its fixed starting
//! settings when nothing could be measured. The settings join the edit
//! that added the step, so one Undo removes both.

use super::Studio;
use crate::studio_model::{
    measured_settings, settings_while_measured, starting_settings, Evidence, Place, Row, StepKind,
    StepRecord,
};
use uuid::Uuid;

/// A step added with settings that change nothing, until a sampling of its
/// place is measured.
#[derive(Clone, Debug)]
pub(super) struct Measuring {
    step: Uuid,
    /// Where the step is: its place is sampled.
    row: Row,
    /// The scenes built before this version were built without the step.
    after: u64,
    /// The history's count of changes once the step's edit was recorded:
    /// the measured settings join that edit while it is the last one.
    changes: u64,
}

impl Studio {
    /// `step` as it is added: with settings that change nothing when its
    /// starting values are measured from what reaches it.
    pub(super) fn start_measured(mut step: StepRecord) -> StepRecord {
        if let StepKind::Operation {
            operation,
            settings,
            ..
        } = &mut step.kind
            && let Some(still) = settings_while_measured(operation)
        {
            *settings = still;
        }
        step
    }

    /// Measures the starting values of `step`, just added at `row`, once
    /// the canvas has sampled its place. Nothing for a step whose settings
    /// are not the ones [`Self::start_measured`] gives.
    pub(super) fn measure_added(&mut self, step: Uuid, row: Row) {
        if self.waiting_settings(step).is_none() {
            return;
        }
        // The edit that added the step, recorded now, so the settings
        // measured later join it.
        self.note_edit();
        // Steps added before it are measured first, one sampling at a time.
        self.measuring.push(Measuring {
            step,
            row,
            after: self.scene_version,
            changes: self.history.changes(),
        });
    }

    /// The place the canvas samples for the histogram: the place of a step
    /// being measured, or else the selected row's.
    pub(super) fn sampled_place(&self) -> Option<Place> {
        match self.measuring.first() {
            Some(measuring) => Some(measuring.row.place(false)),
            None => self.histogram_place(),
        }
    }

    /// Gives the step being measured its settings from `samples`, squares
    /// `side` pixels across, once they are a sampling of its place built
    /// with the step.
    pub(super) fn finish_measuring(&mut self, samples: &[f32], side: usize) {
        if let Some(measuring) = self.measuring_sampled() {
            let sky = psf_studio_core::signal_noise::patch_sky_spread(samples, side);
            self.give_settings(&measuring, sky);
            self.sample_next();
        }
    }

    /// Gives the step being measured its fixed starting values when no
    /// sampling of its place will come: the scenes built with the step ask
    /// for none, as with no stacks to draw, or the sampling stopped.
    pub(super) fn stop_measuring_unsampled(&mut self) {
        let stopped = self.final_wanted.is_none() || self.histogram_failure().is_some();
        if stopped && let Some(measuring) = self.measuring_sampled() {
            self.give_settings(&measuring, None);
            self.sample_next();
        }
    }

    /// Builds the scenes again for the next step waiting, whose place they
    /// now sample.
    fn sample_next(&mut self) {
        if !self.measuring.is_empty() {
            self.refresh_canvas();
        }
    }

    /// The step being measured, taken once the scenes built with it are
    /// the ones the samplings are of. The next step's place is sampled
    /// from the scenes built after this one's settings are written.
    fn measuring_sampled(&mut self) -> Option<Measuring> {
        if self.final_version <= self.measuring.first()?.after {
            return None;
        }
        let measuring = self.measuring.remove(0);
        if let Some(next) = self.measuring.first_mut() {
            next.after = self.scene_version;
        }
        Some(measuring)
    }

    /// Writes the settings of the step `measuring` waits for: from `sky`,
    /// or its fixed starting settings when nothing was measured.
    fn give_settings(
        &mut self,
        measuring: &Measuring,
        sky: Option<psf_studio_core::signal_noise::SkySpread>,
    ) {
        // A step the person changed or removed meanwhile is left as it is.
        let Some(operation) = self.waiting_settings(measuring.step) else {
            return;
        };
        let settings = measured_settings(&operation, &Evidence { sky })
            .unwrap_or_else(|| starting_settings(&operation));
        if !self.document.set_step_settings(measuring.step, settings) {
            return;
        }
        let now = self.document.to_json();
        if !self.history.amend(now, measuring.changes) {
            self.note_edit();
        }
        self.refresh_canvas();
    }

    /// The operation of `step` when it still has the settings it is added
    /// with while it is measured.
    fn waiting_settings(&self, step: Uuid) -> Option<String> {
        let (_, record) = self.document.step(step)?;
        let StepKind::Operation {
            operation,
            settings,
            ..
        } = &record.kind
        else {
            return None;
        };
        (settings_while_measured(operation).as_ref() == Some(settings)).then(|| operation.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::step_operations::BLACK_POINT;

    fn operation(name: &str, settings: serde_json::Value) -> StepRecord {
        StepRecord::new(StepKind::Operation {
            operation: name.to_string(),
            accepts: crate::image_steps::Accepts::Display,
            settings,
        })
    }

    fn settings(step: &StepRecord) -> &serde_json::Value {
        let StepKind::Operation { settings, .. } = &step.kind else {
            panic!("an operation");
        };
        settings
    }

    /// A Black point starts at no change, so the sampling of its place is
    /// of its input; a step whose start is not measured keeps its own.
    #[test]
    fn a_measured_step_starts_changing_nothing() {
        let black = Studio::start_measured(operation(BLACK_POINT, starting_settings(BLACK_POINT)));
        assert_eq!(settings(&black)["amount"], 0.0);
        let curves = crate::studio_model::step_operations::CURVES;
        let kept = Studio::start_measured(operation(curves, starting_settings(curves)));
        assert_eq!(settings(&kept), &starting_settings(curves));
    }
}
