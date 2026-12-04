//! Running the tools when a change needs them, without a click.
//!
//! A change to an input's tools, to a deconvolution, or to how the stars
//! are stretched shows only once the store is prepared again. Studio
//! starts that run itself, a moment after the last change, so a slider
//! being moved does not start one for every value on the way. While the
//! mask brush, a gradient, a heal or a protected region is being drawn,
//! the run waits until that tool is put down. A run a
//! person stopped, or one that failed, is not started again for the same
//! tools: **Run tools** in the top bar starts it, and so does the next
//! change to the tools.

use super::Studio;
use crate::studio_model::InputName;
use std::time::{Duration, Instant};

/// How long the tools to run must stay the same before they run on their
/// own.
const SETTLE: Duration = Duration::from_millis(1200);

/// What Studio remembers to decide when the tools run on their own.
pub(super) struct AutoRun {
    /// Whether the tools run on their own. Off, they run when a person
    /// clicks **Run tools**.
    pub on: bool,
    /// The run now needed, and when it was first needed.
    waiting: Option<(u64, Instant)>,
    /// The last run started here, so it is started once.
    tried: Option<u64>,
}

impl Default for AutoRun {
    fn default() -> Self {
        Self {
            on: true,
            waiting: None,
            tried: None,
        }
    }
}

impl AutoRun {
    /// Whether to start the run `needed` now: a number that changes with
    /// what the run would do, or `None` when nothing needs running.
    /// `busy` says a run, a drag or an opening store is under way.
    pub(super) fn starts(&mut self, needed: Option<u64>, busy: bool, now: Instant) -> bool {
        let Some(needed) = needed.filter(|_| self.on) else {
            self.waiting = None;
            return false;
        };
        if self.tried == Some(needed) {
            return false;
        }
        match self.waiting {
            Some((waiting, since)) if waiting == needed => {
                if busy || now.duration_since(since) < SETTLE {
                    return false;
                }
                self.waiting = None;
                self.tried = Some(needed);
                true
            }
            _ => {
                self.waiting = Some((needed, now));
                false
            }
        }
    }

    /// Whether the run needed is one Studio will not start on its own: it
    /// was stopped, or it failed.
    pub(super) fn gave_up(&self, needed: Option<u64>) -> bool {
        needed.is_some() && self.tried == needed
    }
}

impl Studio {
    /// A number for the run the picture needs now: it changes when the
    /// inputs to prepare, their tools, or the tool steps on layers change.
    /// `None` when nothing needs running or nothing can run.
    pub(super) fn run_needed(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        if self.cannot_run().is_some() {
            return None;
        }
        // An input no layer or mask reads changes nothing in the picture,
        // so its tools do not start a run by themselves: preparing writes
        // every input's store again. Run tools still runs them.
        let inputs: Vec<String> = self
            .inputs_to_run()
            .into_iter()
            .filter(|input| self.input_in_use(input))
            .collect();
        let late: Vec<String> = self
            .late_to_run()
            .into_iter()
            .map(|step| step.identity)
            .collect();
        if inputs.is_empty() && late.is_empty() {
            return None;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        inputs.hash(&mut hasher);
        late.hash(&mut hasher);
        self.tools_signature().hash(&mut hasher);
        Some(hasher.finish())
    }

    /// Whether the picture reads `input`: a layer shows it or a state of
    /// it, such as its stars, or a shared mask is made from it.
    pub(super) fn input_in_use(&self, input: &str) -> bool {
        // A state of an input, such as `red@stars`, is in use with it.
        let base = |name: &str| name.stack().to_string();
        let input = base(input);
        let of = |name: &str| base(name) == input;
        self.document
            .routes()
            .iter()
            .any(|route| route.input == input)
            || self
                .document
                .masks()
                .iter()
                .any(|mask| mask.inputs.iter().any(|read| of(read)))
    }

    /// Whether a person is painting or drawing on the selected row: the
    /// mask brush or a gradient on a row with a mask, a heal, or a region
    /// a background extraction keeps out. Each stroke changes what the
    /// tools after it read, a mask on a layer beneath a tool on the picture
    /// as much as an input step's own mask, so the tools run once, when
    /// the person puts the tool down or selects a row it cannot edit, not
    /// after every pause between strokes.
    pub(super) fn editing_by_hand(&self) -> bool {
        match self.tool {
            super::Tool::Brush | super::Tool::Gradient => self.can_mask(),
            super::Tool::Heal | super::Tool::Protect => true,
            super::Tool::Pan | super::Tool::Crop | super::Tool::Highlight => false,
        }
    }

    /// Starts the tools when a change needs them and nothing else is
    /// under way. Called as Studio follows its work.
    pub(super) fn follow_auto_run(&mut self) {
        self.follow_opening();
        let needed = self.run_needed();
        // A tool on the picture reads the planes Studio derives, so a run
        // waits for the ones still being worked out.
        let busy = self.is_running()
            || self.store_opening.is_some()
            || self.drag.is_some()
            || !self.derive_tasks.is_empty()
            || self.editing_by_hand();
        if self.auto_run.starts(needed, busy, Instant::now()) {
            // What started it, for PSF_STUDIO_TIMING: the inputs Studio
            // takes for out of date, and the tools on layers not run.
            if std::env::var_os("PSF_STUDIO_TIMING").is_some() {
                eprintln!(
                    "automatic run: inputs {:?}, late {:?}",
                    self.inputs_to_run(),
                    self.late_to_run()
                        .into_iter()
                        .map(|step| step.identity)
                        .collect::<Vec<_>>()
                );
            }
            self.run_tools();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_starts_once_the_tools_have_settled_and_only_once() {
        let mut auto = AutoRun::default();
        let start = Instant::now();
        let after = |millis: u64| start + Duration::from_millis(millis);
        // Nothing to run.
        assert!(!auto.starts(None, false, start));
        // A run is needed: not at once, and not while a slider is held.
        assert!(!auto.starts(Some(1), false, after(0)));
        assert!(!auto.starts(Some(1), false, after(600)));
        assert!(!auto.starts(Some(1), true, after(2000)));
        assert!(auto.starts(Some(1), false, after(2100)));
        // Started once: a run that failed or was stopped is left to a
        // person.
        assert!(!auto.starts(Some(1), false, after(9000)));
        assert!(auto.gave_up(Some(1)));
        // Another change to the tools is another run, after it settles.
        assert!(!auto.starts(Some(2), false, after(9100)));
        assert!(!auto.gave_up(Some(2)));
        // A change on the way starts the wait again.
        assert!(!auto.starts(Some(3), false, after(9900)));
        assert!(!auto.starts(Some(3), false, after(10_900)));
        assert!(auto.starts(Some(3), false, after(11_200)));
        // The run done, nothing waits.
        assert!(!auto.starts(None, false, after(12_000)));
    }

    #[test]
    fn nothing_starts_while_automatic_runs_are_off() {
        let mut auto = AutoRun {
            on: false,
            ..AutoRun::default()
        };
        let start = Instant::now();
        assert!(!auto.starts(Some(1), false, start));
        assert!(!auto.starts(Some(1), false, start + Duration::from_secs(5)));
        auto.on = true;
        assert!(!auto.starts(Some(1), false, start + Duration::from_secs(6)));
        assert!(auto.starts(Some(1), false, start + Duration::from_secs(8)));
    }
}
