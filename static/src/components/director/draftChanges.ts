import type { DirectorContribution, DirectorGoal, DirectorLayout, DirectorMosaic, DirectorPlanDraft } from '../../api/types';
import { formatDegrees, separationDegrees, type FramingState } from './framingModel';
import { KNOWN_BANDPASSES, PURPOSES } from './planModel';
import { asGrid, findPanel, panelLabel, turnOf } from './mosaicLayout';

/** What the save bar says changed: a few words per change, against the
 *  state the section loaded with. */

const angle = (value: number) => `${Math.round(value * 10) / 10}°`;
const same = (left: unknown, right: unknown) => JSON.stringify(left) === JSON.stringify(right);

/** What changed in a framing's panels: a grid resized reads as a grid, and
 *  panels placed one by one by name. */
export function describeLayoutChanges(before: DirectorLayout, after: DirectorLayout): string[] {
  const was = asGrid(before);
  const now = asGrid(after);
  // A lock is no place, so a grid locked by hand is still the same grid.
  const locks = after.panels.flatMap(panel => { const old = findPanel(before, panel.id); return old && old.locked !== panel.locked ? [`${panelLabel(panel)} ${panel.locked ? 'locked' : 'unlocked'}`] : []; });
  // Planning a panel at its shot angle turns its target at activation.
  const shotAngles = after.panels.flatMap(panel => { const old = findPanel(before, panel.id); return old && !!old.plan_at_shot_angle !== !!panel.plan_at_shot_angle ? [`${panelLabel(panel)} ${panel.plan_at_shot_angle ? 'planned at the shot angle' : 'back to its planned angle'}`] : []; });
  const list = (ids: string[]) => ids.length > 3 ? `${ids.slice(0, 3).join(', ')} and ${ids.length - 3} more` : ids.join(', ');
  // A panel that was there before and is called something else now.
  const renamed = after.panels.filter(panel => { const old = findPanel(before, panel.id); return !!old && panelLabel(old) !== panelLabel(panel); }).map(panelLabel);
  const names = [
    ...(renamed.length ? [`panel${renamed.length === 1 ? '' : 's'} renamed to ${list(renamed)}`] : []),
    ...(before.name_pattern !== after.name_pattern ? [after.name_pattern ? `later panels named by ${after.name_pattern}` : 'later panels named by their ids'] : []),
  ];
  if (was && now) {
    const grid = (m: DirectorMosaic) => `${m.rows}×${m.columns}, ${m.overlap_percent}% overlap`;
    return [...(same(was, now) ? [] : [`mosaic ${grid(was)} → ${grid(now)}`]), ...names, ...locks, ...shotAngles];
  }
  const changes: string[] = [];
  const added = after.panels.filter(panel => !findPanel(before, panel.id)).map(panelLabel);
  const removed = before.panels.filter(panel => !findPanel(after, panel.id)).map(panelLabel);
  const moved = after.panels.filter(panel => { const old = findPanel(before, panel.id); return !!old && (Math.abs(old.x - panel.x) > 1e-9 || Math.abs(old.y - panel.y) > 1e-9); }).map(panelLabel);
  const turned = after.panels.filter(panel => { const old = findPanel(before, panel.id); return !!old && Math.abs(turnOf(old) - turnOf(panel)) > 1e-9; }).map(panelLabel);
  if (added.length) changes.push(`panel${added.length === 1 ? '' : 's'} ${list(added)} added`);
  if (removed.length) changes.push(`panel${removed.length === 1 ? '' : 's'} ${list(removed)} removed`);
  if (moved.length) changes.push(`panel${moved.length === 1 ? '' : 's'} ${list(moved)} moved`);
  if (turned.length) changes.push(`panel${turned.length === 1 ? '' : 's'} ${list(turned)} turned`);
  changes.push(...names, ...locks, ...shotAngles);
  if (before.min_overlap_percent !== after.min_overlap_percent) changes.push(`minimum overlap ${before.min_overlap_percent}% → ${after.min_overlap_percent}%`);
  return changes;
}

export function describeFramingChanges(before: FramingState | null, after: FramingState | null, rigName: (id: string) => string = id => id): string[] {
  if (!before || !after) return [];
  const changes: string[] = [];
  if (before.targetName !== after.targetName) changes.push(`target name “${before.targetName}” → “${after.targetName}”`);
  if (!same(before.center, after.center)) {
    const moved = separationDegrees(before.center, after.center) * 60;
    changes.push(moved < 1 ? `target moved ${Math.round(moved * 60)}″` : `target moved ${Math.round(moved * 10) / 10}′`);
  }
  if (before.positionAngle !== after.positionAngle) changes.push(`camera angle ${angle(before.positionAngle)} → ${angle(after.positionAngle)}`);
  changes.push(...describeLayoutChanges(before.layout, after.layout));
  if (before.panelRigId !== after.panelRigId) changes.push(`panel rig ${before.panelRigId ? rigName(before.panelRigId) : 'none'} → ${after.panelRigId ? rigName(after.panelRigId) : 'none'}`);
  else if (!same(before.panel, after.panel)) {
    const size = (p: FramingState['panel']) => p ? `${formatDegrees(p.width_degrees)} × ${formatDegrees(p.height_degrees)}` : 'none';
    changes.push(`panel size ${size(before.panel)} → ${size(after.panel)}`);
  }
  if (!same([...before.shownRigIds].sort(), [...after.shownRigIds].sort())) changes.push('rigs compared');
  const framed = (state: FramingState) => new Map(state.rigFramings.map(own => [own.rig_id, own]));
  const was = framed(before);
  const now = framed(after);
  for (const [id, own] of now) {
    if (!was.has(id)) changes.push(`${rigName(id)} framed separately`);
    else if (!same(was.get(id), own)) changes.push(`${rigName(id)} framing`);
  }
  for (const id of was.keys()) if (!now.has(id)) changes.push(`${rigName(id)} back to shared`);
  return changes;
}

const bandpassName = (id: string) => KNOWN_BANDPASSES.find(entry => entry.id === id)?.name ?? id;
const purposeName = (id: string) => PURPOSES.find(entry => entry.id === id)?.name ?? id;
const goalText = (goal: DirectorGoal) => goal.kind === 'hours' ? `${goal.value} h` : `${goal.value} frames per rig`;

export function describePlanChanges(before: DirectorPlanDraft | null, after: DirectorPlanDraft | null, rigName: (id: string) => string = id => id): string[] {
  if (!before || !after) return [];
  const changes: string[] = [];
  const objectiveName = (plan: DirectorPlanDraft, id: string) => bandpassName(plan.objectives.find(objective => objective.id === id)?.bandpass_id ?? id);
  const was = new Map(before.objectives.map(objective => [objective.id, objective]));
  const now = new Map(after.objectives.map(objective => [objective.id, objective]));
  for (const [id, objective] of now) {
    const old = was.get(id);
    const name = bandpassName(objective.bandpass_id);
    if (!old) { changes.push(`${name} added, ${goalText(objective.goal)}`); continue; }
    if (old.bandpass_id !== objective.bandpass_id) changes.push(`${bandpassName(old.bandpass_id)} → ${name}`);
    if (!same(old.goal, objective.goal)) changes.push(`${name} goal ${goalText(old.goal)} → ${goalText(objective.goal)}`);
    if (old.purpose !== objective.purpose) changes.push(`${name} for ${purposeName(objective.purpose).toLowerCase()}`);
    if (old.priority !== objective.priority) changes.push(`${name} priority ${old.priority} → ${objective.priority}`);
  }
  for (const [id, objective] of was) if (!now.has(id)) changes.push(`${bandpassName(objective.bandpass_id)} removed`);
  // A rig's part in an objective is keyed by the pair, not the row id: a
  // rig ticked off and on again is the same part.
  const key = (contribution: DirectorContribution) => `${contribution.rig_id}:${contribution.objective_id}`;
  const parts = (plan: DirectorPlanDraft) => new Map(plan.contributions.map(contribution => [key(contribution), contribution]));
  const oldParts = parts(before);
  const newParts = parts(after);
  // A rig added to or dropped from the plan is one change, not one per
  // objective it turns on or off.
  const shooting = (plan: DirectorPlanDraft) => new Set(plan.contributions.filter(c => c.enabled).map(c => c.rig_id));
  const wasShooting = shooting(before);
  const nowShooting = shooting(after);
  const joined = new Set([...nowShooting].filter(id => !wasShooting.has(id)));
  const dropped = new Set([...wasShooting].filter(id => !nowShooting.has(id)));
  for (const id of joined) changes.push(`${rigName(id)} added`);
  for (const id of dropped) changes.push(`${rigName(id)} dropped`);
  for (const [part, contribution] of newParts) {
    const old = oldParts.get(part);
    const label = `${rigName(contribution.rig_id)} ${objectiveName(after, contribution.objective_id)}`;
    const whole = joined.has(contribution.rig_id) || dropped.has(contribution.rig_id);
    if (!old) { if (!whole) changes.push(`${label} added`); continue; }
    if (old.enabled !== contribution.enabled && !whole) changes.push(`${label} ${contribution.enabled ? 'on' : 'off'}`);
    if (old.exposure_seconds !== contribution.exposure_seconds) changes.push(`${label} exposure ${old.exposure_seconds} s → ${contribution.exposure_seconds} s`);
    const limit = contribution.template.moonlight_limit ?? null;
    if ((old.template.moonlight_limit ?? null) !== limit) changes.push(`${label} moonlight limit ${limit === null ? 'off' : `${limit}×`}`);
    if (!same({ ...old.template, moonlight_limit: null }, { ...contribution.template, moonlight_limit: null })) changes.push(`${label} template ${old.template.name} → ${contribution.template.name}`);
    if (!same(old.goal ?? null, contribution.goal ?? null)) {
      const text = (goal: DirectorGoal | null | undefined) => goal ? (goal.kind === 'hours' ? `${goal.value} h` : `${goal.value} frames`) : "plan's goal";
      changes.push(`${label} goal ${text(old.goal)} → ${text(contribution.goal)}`);
    }
    if (!same([...old.panel_ids].sort(), [...contribution.panel_ids].sort())) changes.push(`${label} panels`);
  }
  for (const [part, contribution] of oldParts) {
    if (!newParts.has(part) && !dropped.has(contribution.rig_id)) changes.push(`${rigName(contribution.rig_id)} ${objectiveName(before, contribution.objective_id)} removed`);
  }
  return changes;
}
