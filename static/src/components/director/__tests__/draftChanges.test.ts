import { describe, expect, it } from 'vitest';
import type { DirectorPlanDraft } from '../../../api/directorTypes';
import { describeFramingChanges, describePlanChanges } from '../draftChanges';
import type { FramingState } from '../framingModel';
import { NUMBERED_PATTERN, gridLayout, nameByPattern, renamePanel, setLocked, setPlanAtShotAngle } from '../mosaicLayout';
import { describeLayoutChanges } from '../draftChanges';

const framing: FramingState = {
  targetName: 'M33', center: { ra_degrees: 23.4621, dec_degrees: 30.66 }, positionAngle: 0,
  layout: gridLayout({ rows: 1, columns: 1, overlap_percent: 20 }), panelRigId: 'rig-a', panel: { width_degrees: 2, height_degrees: 1.5 },
  shownRigIds: [], surveyId: 'dss2_color', viewCenter: { ra_degrees: 23.4621, dec_degrees: 30.66 }, viewFov: 4, rigFramings: [],
};
const rigName = (id: string) => ({ 'rig-a': 'RedCat', 'rig-b': 'C925' })[id] ?? id;

describe('what the save bar says changed', () => {
  it('names framing changes and ignores the view', () => {
    expect(describeFramingChanges(framing, { ...framing, viewFov: 9, viewCenter: { ra_degrees: 1, dec_degrees: 2 } })).toEqual([]);
    expect(describeFramingChanges(framing, {
      ...framing,
      targetName: 'Triangulum',
      center: { ra_degrees: 23.4621, dec_degrees: 30.76 },
      positionAngle: 92.5,
      layout: gridLayout({ rows: 2, columns: 1, overlap_percent: 20 }),
      panelRigId: 'rig-b',
    }, rigName)).toEqual([
      'target name “M33” → “Triangulum”',
      'target moved 6′',
      'camera angle 0° → 92.5°',
      'mosaic 1×1, 20% overlap → 2×1, 20% overlap',
      'panel rig RedCat → C925',
    ]);
    expect(describeFramingChanges(framing, { ...framing, rigFramings: [{ rig_id: 'rig-b', center: null, position_angle_degrees: 10, layout: gridLayout({ rows: 1, columns: 1, overlap_percent: 20 }), panel: null }] }, rigName))
      .toEqual(['C925 framed separately']);
  });

  it('names a lock or unlock on a grid, which is still the same grid', () => {
    const locked = { ...framing, layout: setLocked(framing.layout, 'r1c1', true) };
    expect(describeFramingChanges(framing, locked)).toEqual(['r1c1 locked']);
    expect(describeFramingChanges(locked, framing)).toEqual(['r1c1 unlocked']);
    const grown = { ...locked, layout: setLocked(gridLayout({ rows: 1, columns: 2, overlap_percent: 20 }), 'r1c2', true) };
    expect(describeFramingChanges(framing, grown)).toEqual(['mosaic 1×1, 20% overlap → 1×2, 20% overlap']);
    expect(describeFramingChanges({ ...framing, layout: gridLayout({ rows: 1, columns: 2, overlap_percent: 20 }) }, grown)).toEqual(['r1c2 locked']);
  });

  it('names a panel planned at its shot angle, and back', () => {
    const locked = { ...framing, layout: setLocked(framing.layout, 'r1c1', true) };
    const shot = { ...locked, layout: setPlanAtShotAngle(locked.layout, 'r1c1', true) };
    expect(describeFramingChanges(locked, shot)).toEqual(['r1c1 planned at the shot angle']);
    expect(describeFramingChanges(shot, locked)).toEqual(['r1c1 back to its planned angle']);
  });

  it('names plan changes by bandpass and rig', () => {
    const before: DirectorPlanDraft = { project_id: 'p', revision: 3, updated_at_ms: 1,
      objectives: [{ id: 'o1', bandpass_id: 'h_alpha', purpose: 'faint_detail', goal: { kind: 'frames', value: 40 }, priority: 1 }],
      contributions: [{ id: 'c1', objective_id: 'o1', rig_id: 'rig-a', template: { template_guid: null, template_id: 1, name: 'Ha', filter_name: 'Ha', gain: 100, offset: 30, bin: 1, readout_mode: null }, exposure_seconds: 300, panel_ids: [], enabled: true }] };
    expect(describePlanChanges(before, before)).toEqual([]);
    const after: DirectorPlanDraft = {
      ...before,
      objectives: [{ ...before.objectives[0], goal: { kind: 'frames', value: 120 } }, { id: 'o2', bandpass_id: 'oiii', purpose: 'faint_detail', goal: { kind: 'hours', value: 6 }, priority: 1 }],
      contributions: [{ ...before.contributions[0], exposure_seconds: 600 }, { ...before.contributions[0], id: 'c2', rig_id: 'rig-b' }],
    };
    const changes = describePlanChanges(before, after, rigName);
    expect(changes).toContain('H-alpha goal 40 frames per rig → 120 frames per rig');
    expect(changes).toContain('RedCat H-alpha exposure 300 s → 600 s');
    // A rig new to the plan is one change, not one per objective.
    expect(changes).toContain('C925 added');
    expect(changes).not.toContain('C925 H-alpha added');
    expect(changes.some(change => change.endsWith('added, 6 h'))).toBe(true);
    expect(describePlanChanges(after, before, rigName)).toContain('C925 dropped');
    // Dropped keeps its parts switched off; one objective off is still named.
    const off = { ...before, contributions: [{ ...before.contributions[0], enabled: false }] };
    expect(describePlanChanges(before, off, rigName)).toEqual(['RedCat dropped']);
    expect(describePlanChanges(off, before, rigName)).toEqual(['RedCat added']);
    const two = { ...before, contributions: [...before.contributions, { ...before.contributions[0], id: 'c3', objective_id: 'o2' }], objectives: after.objectives };
    const oneOff = { ...two, contributions: [two.contributions[0], { ...two.contributions[1], enabled: false }] };
    expect(describePlanChanges(two, oneOff, rigName)).toEqual(['RedCat O III off']);
  });
});

describe('panel names in the change list', () => {
  it('says which panels were renamed and how later panels are named', () => {
    const grid = gridLayout({ rows: 1, columns: 2, overlap_percent: 20 });
    expect(describeLayoutChanges(grid, renamePanel(grid, 'r1c2', 'West wing'))).toEqual(['panel renamed to West wing']);
    expect(describeLayoutChanges(grid, nameByPattern(grid, NUMBERED_PATTERN))).toEqual(['panels renamed to Panel 1, Panel 2', 'later panels named by Panel {n}']);
    expect(describeLayoutChanges(nameByPattern(grid, NUMBERED_PATTERN), grid)).toEqual(['panels renamed to r1c1, r1c2', 'later panels named by their ids']);
    // A named panel is listed by its name when it is locked or moved.
    const named = renamePanel(grid, 'r1c1', 'Core');
    expect(describeLayoutChanges(named, setLocked(named, 'r1c1', true))).toEqual(['Core locked']);
    expect(describeLayoutChanges(named, { ...named, panels: named.panels.map(panel => panel.id === 'r1c1' ? { ...panel, x: panel.x - 0.1 } : panel) })).toEqual(['panel Core moved']);
  });
});
