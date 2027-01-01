//! Which of several equally important goals to shoot first, by what
//! moonlight costs each of them now and for the rest of the night.
use super::*;
use crate::Goal;
use serde::{Deserialize, Serialize};

/// What moonlight costs one goal at an instant.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MoonlightCost {
    pub goal_id: String,
    /// A multiple of the moonless exposure.
    pub penalty: f64,
    /// The most its template accepts, when that has a limit.
    pub limit: Option<f64>,
}

/// A goal's place among goals of the same priority; a higher one goes first.
/// The first part keeps goals that are not measured apart from those that
/// are, since the two are ranked by different numbers.
type Place = (u8, u64);

/// Whether the goal still needs a frame, and one begun now would end inside
/// `windows` and the night.
fn could_start(goal: &Goal, windows: &[Interval], state: &State) -> bool {
    let end = state
        .now_ms
        .saturating_add(goal.exposure_ms)
        .saturating_add(goal.overhead_ms);
    u64::from(goal.accepted) + u64::from(goal.pending) < u64::from(goal.requested)
        && goal.attempts_remaining > 0
        && state.completion_deadline_ms.is_none_or(|last| end <= last)
        && windows
            .iter()
            .any(|w| w.start_ms <= state.now_ms && end <= w.end_ms)
}

/// Ascending order for non-negative numbers.
fn more(value: f64) -> u64 {
    value.max(0.0).to_bits()
}

/// Descending order for non-negative numbers.
fn less(value: f64) -> u64 {
    u64::MAX - more(value)
}

impl BoundGeometry {
    /// What moonlight costs this goal at `at`, as a multiple of the moonless
    /// exposure. `None` for a goal without a moonlight rule, or a sky the
    /// model does not cover.
    pub fn moonlight_penalty(&self, goal_id: &str, at: u64) -> Option<f64> {
        self.moonlight.get(goal_id)?.penalty_at(at)
    }

    /// What moonlight costs each measured goal that could start now if the
    /// Moon were down, the costliest first. It lets a host explain a choice;
    /// [`Self::evaluate`] makes it.
    pub fn moonlight_costs(&self, request: &Request) -> Result<Vec<MoonlightCost>, Error> {
        let mut costs = Vec::new();
        for goal in &request.assignment.goals {
            let Some(windows) = self.non_lunar_windows.get(&goal.id) else {
                return Err(Error::InvalidConstraints);
            };
            if !could_start(goal, windows, &request.state) {
                continue;
            }
            let Some(penalty) = self.moonlight_penalty(&goal.id, request.state.now_ms) else {
                continue;
            };
            let recipe = self
                .source
                .resolve(&goal.id)
                .map_err(Error::Program)?
                .recipe;
            costs.push(MoonlightCost {
                goal_id: goal.id.clone(),
                penalty,
                limit: recipe.moonlight.and_then(|rule| rule.limit),
            });
        }
        costs.sort_by(|a, b| b.penalty.total_cmp(&a.penalty));
        Ok(costs)
    }

    /// Whether the goals may be ranked for a dark sky now: the one moonlight
    /// harms most, of those that could start, has no clearly darker time
    /// ahead tonight.
    pub(super) fn is_dark_time<'a>(
        &self,
        goals: impl Iterator<Item = &'a Goal>,
        state: &State,
    ) -> bool {
        let now = state.now_ms;
        let deadline = state.completion_deadline_ms.unwrap_or(u64::MAX);
        goals
            .filter(|g| could_start(g, &self.windows[&g.id], state))
            .filter_map(|g| Some((&g.id, self.moonlight.get(&g.id)?)))
            .max_by(|a, b| a.1.sensitivity().total_cmp(&b.1.sensitivity()))
            .is_none_or(|(id, course)| {
                let rest: Vec<Interval> = self.windows[id]
                    .iter()
                    .map(|w| Interval {
                        start_ms: w.start_ms,
                        end_ms: w.end_ms.min(deadline),
                    })
                    .filter(|w| w.start_ms < w.end_ms)
                    .collect();
                course.is_dark_time(now, &rest)
            })
    }

    /// Goal priorities for this instant, or `None` when no recipe has a
    /// moonlight rule. An objective's priority always comes first. Among
    /// equals, a dark time goes to the filter moonlight harms most, and a
    /// bright one to the work it costs least.
    pub(super) fn rank_by_moonlight(
        &self,
        request: &Request,
    ) -> Result<Option<BTreeMap<String, u32>>, Error> {
        if self.moonlight.is_empty() {
            return Ok(None);
        }
        // `request` comes with the allocation's own priorities.
        let goals = &request.assignment.goals;
        let mut dark: BTreeMap<u32, bool> = BTreeMap::new();
        for goal in goals {
            dark.entry(goal.priority).or_insert_with(|| {
                self.is_dark_time(
                    goals.iter().filter(|g| g.priority == goal.priority),
                    &request.state,
                )
            });
        }
        let mut keys: BTreeMap<&str, (u32, Place)> = BTreeMap::new();
        for goal in goals {
            let place = match (self.moonlight.get(&goal.id), dark[&goal.priority]) {
                (Some(course), true) => (1, more(course.sensitivity())),
                (Some(course), false) => (
                    2,
                    less(course.penalty_at(request.state.now_ms).unwrap_or(f64::MAX)),
                ),
                (None, dark) => {
                    let aversion = self.aversion(&goal.id)?;
                    // Work the Moon rules keep for dark skies goes before
                    // measured work in the dark; the rest comes last.
                    (if dark && aversion > 0.0 { 2 } else { 0 }, more(aversion))
                }
            };
            keys.insert(&goal.id, (goal.priority, place));
        }
        let ordered: std::collections::BTreeSet<_> = keys.values().copied().collect();
        let ranks: BTreeMap<_, _> = ordered
            .into_iter()
            .enumerate()
            .map(|(rank, key)| (key, rank as u32))
            .collect();
        Ok(Some(
            keys.into_iter()
                .map(|(id, key)| (id.to_owned(), ranks[&key]))
                .collect(),
        ))
    }

    /// How good a time this instant is for each goal, from 0 to 1, as the
    /// observing preferences weigh it. A measured goal is rated by what
    /// moonlight costs it. Any other is rated by its recipe's own aversion,
    /// while its hard Moon windows permit it.
    pub(super) fn moonlight_opportunities(
        &self,
        goals: &[Goal],
        state: &State,
    ) -> Result<BTreeMap<String, f64>, Error> {
        let dark = self.moonlight.is_empty() || self.is_dark_time(goals.iter(), state);
        let penalty = |course: &Course| course.penalty_at(state.now_ms).unwrap_or(f64::MAX);
        let most = self
            .moonlight
            .values()
            .map(Course::sensitivity)
            .fold(0.0, f64::max);
        let least = self
            .moonlight
            .values()
            .map(penalty)
            .fold(f64::MAX, f64::min);
        goals
            .iter()
            .map(|goal| {
                let rating = match self.moonlight.get(&goal.id) {
                    Some(course) if dark => course.sensitivity() / most,
                    Some(course) => least / penalty(course),
                    None if dark => self.aversion(&goal.id)?,
                    None => 0.0,
                };
                Ok((goal.id.clone(), rating))
            })
            .collect()
    }

    /// How much the recipe's own Moon rules avoid the Moon, from 0 to 1.
    pub(super) fn aversion(&self, goal_id: &str) -> Result<f64, Error> {
        self.source
            .resolve(goal_id)
            .map_err(Error::Program)?
            .recipe
            .moon
            .as_ref()
            .map_or(Ok(0.0), |policy| policy.aversion())
            .map_err(|_| Error::InvalidConstraints)
    }
}
