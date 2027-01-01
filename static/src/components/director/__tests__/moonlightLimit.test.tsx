import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { DirectorLibraryTemplate, DirectorPlanDraft, DirectorTemplate } from '../../../api/types';
import MoonlightLimit from '../MoonlightLimit';
import { defaultMoonPolicy, moonlightLimitProblem } from '../moonPolicy';
import { describePlanChanges } from '../draftChanges';
import { bindOwnTemplates, choiceFrom, libraryChoice, ownChoice, planProblem, withMoonlightLimit } from '../planModel';

const camera = { name: 'OIII 300', filter_name: 'OIII', gain: 100, offset: 30, bin: 1, readout_mode: null, moon: defaultMoonPolicy() };
const bandpass = { id: 'oiii', name: 'OIII', kind: 'narrowband' } as DirectorTemplate['bandpass'];
const guid = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
const own: DirectorTemplate = { ...camera, id: 4, guid, profile_id: 'p', default_exposure: 300, bandpass };
const shared: DirectorLibraryTemplate = { ...camera, id: guid, revision: 1, default_exposure_seconds: 300, updated_at_ms: 1, bandpass, moonlight_limit: 3 };
const plan = (template: DirectorPlanDraft['contributions'][number]['template']): DirectorPlanDraft => ({
  project_id: 'plan', revision: 1, updated_at_ms: 1,
  objectives: [{ id: 'o', bandpass_id: 'oiii', purpose: 'faint_detail', goal: { kind: 'hours', value: 4 }, priority: 1 }],
  contributions: [{ id: 'c', objective_id: 'o', rig_id: 'r', template, exposure_seconds: 300, panel_ids: [], enabled: true }],
} as DirectorPlanDraft);

it('a library limit survives binding to the row activation wrote', () => {
  const bound = bindOwnTemplates(plan(libraryChoice(shared)), { r: [own] });
  expect(bound.contributions[0].template).toEqual({ ...choiceFrom(own), moonlight_limit: 3 });
});

it('a choice without a limit has no key for one, as the server sends it', () => {
  expect('moonlight_limit' in libraryChoice({ ...shared, moonlight_limit: null })).toBe(false);
  expect('moonlight_limit' in ownChoice(own, undefined)).toBe(false);
  expect('moonlight_limit' in withMoonlightLimit(libraryChoice(shared), null)).toBe(false);
});

it('names a changed limit, and only that', () => {
  const before = plan(choiceFrom(own));
  const after = plan(withMoonlightLimit(choiceFrom(own), 2.5));
  expect(describePlanChanges(before, after, () => 'Rig')).toEqual(['Rig O III moonlight limit 2.5×']);
  expect(describePlanChanges(after, before, () => 'Rig')).toEqual(['Rig O III moonlight limit off']);
});

it('refuses a limit that moonlight always or never reaches', () => {
  for (const limit of [1, 0, 101, Number.NaN]) {
    expect(moonlightLimitProblem(limit)).not.toBeNull();
    expect(planProblem(plan(withMoonlightLimit(choiceFrom(own), limit)))).toContain('moonlight limit');
  }
  expect(moonlightLimitProblem(null)).toBeNull();
  expect(planProblem(plan(withMoonlightLimit(choiceFrom(own), 1.1)))).toBeNull();
});

it('turns a limit on at three times, edits it and turns it off', () => {
  const change = vi.fn();
  const { rerender } = render(<MoonlightLimit label="OIII" value={null} onChange={change} />);
  fireEvent.click(screen.getByLabelText('Limit moonlight for OIII'));
  expect(change).toHaveBeenLastCalledWith(3);
  rerender(<MoonlightLimit label="OIII" value={3} onChange={change} />);
  fireEvent.change(screen.getByLabelText('Moonlight limit for OIII'), { target: { value: '2.5' } });
  expect(change).toHaveBeenLastCalledWith(2.5);
  fireEvent.click(screen.getByLabelText('Limit moonlight for OIII'));
  expect(change).toHaveBeenLastCalledWith(null);
});

it('says what a limit needs on the rig', () => {
  const { rerender } = render(<MoonlightLimit label="OIII" value={3} mode={null} onChange={() => {}} />);
  expect(screen.getByRole('note').textContent).toContain('Applies when Director schedules this rig');
  rerender(<MoonlightLimit label="OIII" value={3} mode="target_scheduler" onChange={() => {}} />);
  expect(screen.getByRole('note').textContent).toBe('Target Scheduler does not use this limit.');
  rerender(<MoonlightLimit label="OIII" value={null} mode="director" onChange={() => {}} />);
  expect(screen.queryByRole('note')).toBeNull();
});
