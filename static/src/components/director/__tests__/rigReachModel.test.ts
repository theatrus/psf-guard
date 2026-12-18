import { describe, expect, it } from 'vitest';
import { describeReach, describeRigProblem } from '../rigReachModel';

const NOW = 1_800_000_000_000;
const DAY = 86_400_000;

describe('rig problems in words', () => {
  it('says what to do when the Sync plugin stops pulling planning', () => {
    expect(describeRigProblem({ kind: 'planning_not_pulled', merged_ms: NOW - 60_000, planning_pulled_ms: NOW - 5 * DAY, changes_waiting: true }, NOW))
      .toBe('The Sync plugin sends captures but has not pulled planning for 5 d, so N.I.N.A. does not have the latest plan changes. Click Pull planning in the Sync plugin, or add the Pull PSF Guard Planning instruction to the sequence.');
    expect(describeRigProblem({ kind: 'planning_not_pulled', merged_ms: NOW - 60_000, planning_pulled_ms: null, changes_waiting: false }, NOW))
      .toMatch(/^The Sync plugin sends captures but has not pulled planning yet\. /);
  });

  it('says which scheduler runs a Director rig that stopped pulling its program', () => {
    expect(describeRigProblem({ kind: 'program_not_pulled', active_ms: NOW - 60_000, active_from: 'target_scheduler', program_pulled_ms: NOW - 10 * DAY }, NOW))
      .toBe('The Director plugin has not pulled its program for 10 d, and the Sync plugin still calls: Target Scheduler picks the targets. Check the Director plugin in N.I.N.A.');
    expect(describeRigProblem({ kind: 'program_not_pulled', active_ms: NOW - 60_000, active_from: 'director', program_pulled_ms: null }, NOW))
      .toBe('The Director plugin calls in but has not pulled its program yet. Check the Director plugin in N.I.N.A.');
  });

  it('names a rig with nothing paired', () => {
    expect(describeRigProblem({ kind: 'no_plugin_paired' }, NOW)).toBe('No plugin is paired, so this rig sends no captures and gets no planning. Pair the Sync plugin in Rig setup.');
  });

  it('lists the times it has, and nothing when it has none', () => {
    const none = { planning_pulled_ms: null, grades_pulled_ms: null, merged_ms: null, scheduling_applied_ms: null, changes_waiting: false, problems: [] };
    expect(describeReach(none, NOW)).toBeNull();
    expect(describeReach({ ...none, grades_pulled_ms: NOW - 3 * 3_600_000, scheduling_applied_ms: NOW - 120_000 }, NOW))
      .toBe('Grades pulled 3 h ago, rig scheduling applied 2 min ago');
  });
});
