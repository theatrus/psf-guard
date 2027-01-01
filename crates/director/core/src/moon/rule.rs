//! What a recipe may cost in moonlight, and which equal work to shoot first.
//!
//! [`MoonlightRule`] carries the filter's measured response to moonlight and,
//! when the template sets one, the most extra exposure time it accepts. It
//! works beside [`super::MoonPolicy`], which knows only where the Moon is: an
//! exposure needs both to allow it.

use super::light::{MoonlightResponse, MoonlitSky, SkyInstant, CLOSEST_MOON_DEGREES};
use crate::visibility::{IcrsPosition, Site, SkyPath, VisibilityError};
use crate::windows::{Interval, MAX_WINDOWS};
use serde::{Deserialize, Serialize};

/// The range a limit may be set in. Below the lowest, the faintest crescent
/// would stop the work.
pub const LOWEST_LIMIT: f64 = 1.1;
pub const HIGHEST_LIMIT: f64 = 100.0;

/// How far apart the sky is computed. Moonlight changes slowly, and the
/// brighter end of each step decides for the whole of it.
const STEP_MS: u64 = 5 * 60_000;
/// A sky costing less than this is as good as dark.
const AS_GOOD_AS_DARK: f64 = 1.1;
/// Moonlight is fainter now than later when it costs this much less than
/// the rest of the night does on average.
const FAINTER_THAN_LATER: f64 = 0.9;

/// Whether `limit` may be a template's moonlight limit.
pub fn limit_is_valid(limit: f64) -> bool {
    limit.is_finite() && (LOWEST_LIMIT..=HIGHEST_LIMIT).contains(&limit)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MoonlightRule {
    /// How the rig's frames through this filter respond to moonlight.
    pub response: MoonlightResponse,
    /// Skip the work while moonlight costs more than this many times the
    /// moonless exposure. Absent ranks the work and never skips it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
}

impl MoonlightRule {
    pub fn is_valid(&self) -> bool {
        self.response.is_valid() && self.limit.is_none_or(limit_is_valid)
    }

    /// Whether the limit allows work under `sky`. Where the model has no
    /// answer the limit does not decide, except close to the Moon, which is
    /// the brightest sky there is.
    fn allows(&self, sky: &MoonlitSky) -> bool {
        let Some(limit) = self.limit else { return true };
        match self.response.penalty(sky) {
            Some(penalty) => penalty <= limit,
            None => {
                sky.moon_altitude_degrees <= 0.0 || sky.separation_degrees >= CLOSEST_MOON_DEGREES
            }
        }
    }
}

/// The Moon over one site through a span, for any number of targets.
pub(crate) struct SkyTrack(Vec<(u64, SkyInstant)>);

/// One target's sky at each instant of a [`SkyTrack`].
pub(crate) struct TargetSky(Vec<(u64, MoonlitSky)>);

impl SkyTrack {
    pub fn new(site: Site, span: Interval) -> Result<Self, VisibilityError> {
        if span.start_ms >= span.end_ms || span.end_ms - span.start_ms > 86_400_000 {
            return Err(VisibilityError::InvalidSpan);
        }
        let mut instants = Vec::new();
        let mut at = span.start_ms;
        loop {
            let sky = SkyInstant::at(site, at).ok_or(VisibilityError::AstronomyUnavailable)?;
            instants.push((at, sky));
            if at >= span.end_ms {
                return Ok(Self(instants));
            }
            at = (at + STEP_MS).min(span.end_ms);
        }
    }

    pub fn over(&self, target: impl SkyPath) -> Result<TargetSky, VisibilityError> {
        self.0
            .iter()
            .map(|(at, sky)| {
                let position: IcrsPosition = target.at(*at);
                sky.over(position)
                    .map(|sky| (*at, sky))
                    .ok_or(VisibilityError::AstronomyUnavailable)
            })
            .collect::<Result<_, _>>()
            .map(TargetSky)
    }
}

/// One step of a recipe's night.
#[derive(Clone, Copy, Debug)]
struct Step {
    span: Interval,
    /// The higher penalty of the step's two ends; `None` outside the model.
    penalty: Option<f64>,
    allowed: bool,
}

/// What moonlight costs one recipe on one target through the night.
#[derive(Clone, Debug)]
pub(crate) struct Course {
    steps: Vec<Step>,
    sensitivity: f64,
}

impl Course {
    pub fn new(rule: &MoonlightRule, sky: &TargetSky) -> Self {
        let steps = sky
            .0
            .windows(2)
            .map(|pair| {
                let ends = [&pair[0].1, &pair[1].1];
                let [start, end] = ends.map(|sky| rule.response.penalty(sky));
                Step {
                    span: Interval {
                        start_ms: pair[0].0,
                        end_ms: pair[1].0,
                    },
                    penalty: start.zip(end).map(|(a, b)| a.max(b)),
                    allowed: ends.iter().all(|sky| rule.allows(sky)),
                }
            })
            .collect();
        Self {
            steps,
            sensitivity: rule.response.moonlight,
        }
    }

    /// When the limit allows the work.
    pub fn windows(&self) -> Result<Vec<Interval>, VisibilityError> {
        let mut windows: Vec<Interval> = vec![];
        for step in self.steps.iter().filter(|step| step.allowed) {
            if let Some(last) = windows.last_mut()
                && last.end_ms == step.span.start_ms
            {
                last.end_ms = step.span.end_ms;
            } else if windows.len() >= MAX_WINDOWS {
                return Err(VisibilityError::TooManyVisibilityWindows);
            } else {
                windows.push(step.span);
            }
        }
        Ok(windows)
    }

    /// How strongly moonlight affects the filter.
    pub fn sensitivity(&self) -> f64 {
        self.sensitivity
    }

    pub fn penalty_at(&self, at: u64) -> Option<f64> {
        let after = self.steps.partition_point(|step| step.span.end_ms <= at);
        let step = self.steps.get(after)?;
        (step.span.start_ms <= at).then_some(step.penalty).flatten()
    }

    /// Whether `now` is a good time for work that moonlight harms: the sky
    /// is as good as dark, or clearly darker than `rest`, the time the work
    /// has left tonight.
    pub fn is_dark_time(&self, now: u64, rest: &[Interval]) -> bool {
        let Some(penalty) = self.penalty_at(now) else {
            return true;
        };
        if penalty <= AS_GOOD_AS_DARK {
            return true;
        }
        let (mut sum, mut time) = (0.0, 0.0);
        for step in &self.steps {
            let Some(cost) = step.penalty else { continue };
            for window in rest {
                let start = step.span.start_ms.max(window.start_ms).max(now);
                let end = step.span.end_ms.min(window.end_ms);
                if start < end {
                    let length = (end - start) as f64;
                    sum += cost * length;
                    time += length;
                }
            }
        }
        time > 0.0 && penalty < FAINTER_THAN_LATER * sum / time
    }
}
