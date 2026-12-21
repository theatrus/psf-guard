//! Preparation stays bound to the same computed geometry for its whole lifetime.

use super::{BoundGeometry, Constraints, Error};
use crate::preparation::{Command, Completion, Context, Estimates, Next, Observation, Preparation};
use crate::program::LocalState;
use crate::{Decision, Request};
mod checkpoint;

/// Geometry-aware native operation policy, not durable execution authority.
/// The inner reducer cannot be extracted to bypass current constraint checks.
/// Hosts must still journal commands before dispatch and reserve captures.
#[derive(Debug)]
pub struct GeometryPreparation<'a> {
    geometry: &'a BoundGeometry,
    inner: Preparation,
    initial: Request,
    local: LocalState,
    active: Option<crate::priority::ActiveGoal>,
}

/// A preparation to start: its id, the goal it prepares for, the rig's
/// local state, and how long each operation is expected to take.
#[derive(Debug)]
pub struct PreparationStart<'a> {
    pub id: String,
    pub goal_id: &'a str,
    pub local: LocalState,
    pub estimates: Estimates,
}

impl BoundGeometry {
    pub fn preparation(
        &self,
        id: String,
        request: &Request,
        current: &Constraints,
        goal_id: &str,
        local: LocalState,
        estimates: Estimates,
    ) -> Result<GeometryPreparation<'_>, Error> {
        let start = PreparationStart {
            id,
            goal_id,
            local,
            estimates,
        };
        self.preparation_with_active(start, request, current, None)
    }

    pub fn preparation_with_active(
        &self,
        start: PreparationStart<'_>,
        request: &Request,
        current: &Constraints,
        active: Option<crate::priority::ActiveGoal>,
    ) -> Result<GeometryPreparation<'_>, Error> {
        let PreparationStart {
            id,
            goal_id,
            local,
            estimates,
        } = start;
        if self.source.snapshot().observing_preferences.is_some()
            && !matches!(self.evaluate_with_active(request, current, active.as_ref())?, Decision::Acquire { goal_id: chosen, .. } if chosen == goal_id)
        {
            return Err(Error::InvalidPreferences);
        }
        let narrowed = self.narrow_preparation(request, goal_id)?;
        self.check_current(request, current)?;
        let context = self
            .source
            .preparation_context(goal_id, local.clone())
            .map_err(Error::Program)?;
        let inner =
            Preparation::new(id, &narrowed, context, estimates).map_err(Error::Preparation)?;
        Ok(GeometryPreparation {
            geometry: self,
            inner,
            initial: request.clone(),
            local,
            active,
        })
    }

    fn narrow_preparation(&self, request: &Request, goal_id: &str) -> Result<Request, Error> {
        let mut narrowed = self.narrow(request)?;
        if self.source.snapshot().observing_preferences.is_some() {
            // Freeze this exposure's choice, not its feasibility. Slow native
            // operations still must fit, but cannot oscillate between targets.
            for goal in &mut narrowed.assignment.goals {
                goal.priority = u32::from(goal.id == goal_id);
            }
        }
        Ok(narrowed)
    }
}

impl GeometryPreparation<'_> {
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    pub fn estimates(&self) -> Estimates {
        self.inner.estimates()
    }

    /// Informational only; next must still revalidate before reservation.
    pub fn steps_completed(&self) -> bool {
        self.inner.steps_completed()
    }

    /// Supply original program intent with projected progress and fresh state.
    /// Remaining setup plus exposure must fit one computed window. Any changed
    /// constraint latches a check-in even if the next snapshot changes back.
    /// In-flight actions retain their receipt obligation; safety stops still win.
    pub fn next(&mut self, request: &Request, current: &Constraints) -> Result<Next, Error> {
        let narrowed = self
            .geometry
            .narrow_preparation(request, &self.inner.context().goal_id)?;
        let changed = self.geometry.check_current(request, current).is_err();
        self.inner
            .next_with_constraint_change(&narrowed, changed)
            .map_err(Error::Preparation)
    }

    /// Feasibility of this exact pending operation after native before-hooks.
    /// Never returns Run, changes its issue time, or grants recovery replay.
    /// A refusal is sticky, while correlated completion remains admissible.
    pub fn check_pending_dispatch(
        &mut self,
        request: &Request,
        current: &Constraints,
        command: &Command,
    ) -> Result<Decision, Error> {
        let narrowed = self
            .geometry
            .narrow_preparation(request, &self.inner.context().goal_id)?;
        let changed = self.geometry.check_current(request, current).is_err();
        self.inner
            .check_pending_dispatch_with_constraint_change(&narrowed, command, changed)
            .map_err(Error::Preparation)
    }

    /// Latest start for this issued command within the complete bound geometry.
    pub fn check_pending_dispatch_deadline(
        &mut self,
        request: &Request,
        current: &Constraints,
        command: &Command,
    ) -> Result<crate::dispatch::DispatchCheck, Error> {
        let narrowed = self
            .geometry
            .narrow_preparation(request, &self.inner.context().goal_id)?;
        let changed = self.geometry.check_current(request, current).is_err();
        self.inner
            .check_pending_dispatch_deadline_with_constraint_change(&narrowed, command, changed)
            .map_err(Error::Preparation)
    }

    /// Uses only this preparation's bound geometry and remaining capture overhead.
    /// The caller must still own a correlated, newly reserved capture.
    pub fn check_capture_dispatch_deadline(
        &mut self,
        request: &Request,
        current: &Constraints,
    ) -> Result<crate::dispatch::DispatchCheck, Error> {
        let narrowed = self
            .geometry
            .narrow_preparation(request, &self.inner.context().goal_id)?;
        let changed = self.geometry.check_current(request, current).is_err();
        self.inner
            .check_capture_dispatch_deadline_with_constraint_change(&narrowed, changed)
            .map_err(Error::Preparation)
    }

    /// Receipts remain admissible after a constraint change or safety stop.
    pub fn complete(&mut self, completion: Completion) -> Result<(), Error> {
        self.inner.complete(completion).map_err(Error::Preparation)
    }

    pub fn context(&self) -> &Context {
        self.inner.context()
    }

    pub fn pending(&self) -> Option<&Command> {
        self.inner.pending()
    }

    pub fn observations(&self) -> &[Observation] {
        self.inner.observations()
    }

    pub fn halted(&self) -> Option<&Decision> {
        self.inner.halted()
    }
}
