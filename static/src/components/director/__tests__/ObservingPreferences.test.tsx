import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import ObservingPreferences from '../ObservingPreferences';
import type { ObservingSettings } from '../../../api/types';

const empty = (scope: ObservingSettings['scope'], scope_id: string): ObservingSettings => ({ scope, scope_id, revision: 0, enabled: null, site_id: null, project_order: null, overrides: { weights: {}, importance: null, minimum_dwell_ms: null, switch_margin: null } });
const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });
function mount(conflict = false, rigs = [{ id: 'rig', name: 'RedCat' }], extras: { id: string; name: string }[] = []) {
  const saved: ObservingSettings[] = [];
  const rig = { ...empty('rig', 'rig'), site_id: 'site' };
  const global = { ...empty('global', 'global'), project_order: ['andromeda', 'orion'], scheduling: { minimum_altitude_degrees: 25 } };
  server.use(
    http.get('/api/director/v1/rigs/profiles', () => ok([])),
    http.get('/api/director/v1/preferences', () => ok({ global_id: 'global', sites: [{ id: 'site', name: 'Mountain' }], presets: {} })),
    http.get('/api/director/v1/rigs/rig/preferences', () => ok({ enabled: false, project_order: global.project_order, order_source: { scope: 'global' }, settings: [global, empty('site', 'site'), rig] })),
    http.get('/api/director/v1/preferences/:scope/:id', ({ params }) => ok(params.scope === 'rig' ? rig : params.scope === 'global' ? global : empty('site', String(params.id)))),
    http.put('/api/director/v1/preferences/:scope/:id', async ({ request }) => { const body = await request.json() as ObservingSettings; saved.push(body); return conflict ? HttpResponse.json({ success: false, error: 'revision conflicts' }, { status: 409 }) : ok({ ...body, revision: body.revision + 1 }); }),
  );
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } })}><ObservingPreferences projectId="orion" rigs={rigs} projects={[{ id: 'orion', name: 'Orion' }, { id: 'andromeda', name: 'Andromeda' }, ...extras]} /></QueryClientProvider>);
  return saved;
}

describe('project priority controls', () => {
  it('starts folded, saying where this plan stands in the global order', async () => {
    mount();
    const fold = (await screen.findByText(/this plan is 2 of 2 in the global order/)).closest('details')!;
    expect(fold).not.toHaveAttribute('open');
    expect(within(fold).getByText('Project priority')).toBeInTheDocument();
  });

  it('saves a global ordered list without project weights', async () => {
    const saved = mount();
    fireEvent.click(await screen.findByRole('button', { name: 'Move Orion up' }));
    expect(within(screen.getByRole('list', { name: 'Ranked projects' })).getAllByRole('listitem')[0]).toHaveTextContent('Orion');
    expect(screen.queryByRole('option', { name: 'Project override' })).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/Importance/)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await screen.findByText('Project priority saved.');
    expect(saved[0]).toMatchObject({ scope: 'global', project_order: ['orion', 'andromeda'], revision: 0, overrides: empty('global', 'global').overrides });
  });
  it('saves an order beyond the former 256 project limit and updates the current rank', async () => {
    const saved = mount(false, [], Array.from({ length: 255 }, (_, i) => ({ id: String(i), name: `Sky ${i}` })));
    await screen.findByText('Show this plan (2 of 257)');
    fireEvent.click(screen.getByLabelText('Move Orion up'));
    expect(screen.getByText('Show this plan (1 of 257)')).toBeEnabled();
    fireEvent.click(screen.getByText('Save priority'));
    await screen.findByText('Project priority saved.');
    expect(saved[0].project_order).toHaveLength(257);
  });
  it('moves directly, keeping the other plans in order until saved', async () => {
    const saved = mount(false, [], [{ id: 'a', name: 'A' }, { id: 'b', name: 'B' }]);
    fireEvent.click(await screen.findByRole('button', { name: 'Move Orion from position 2' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Move to position' }));
    const input = dialog.getByRole('spinbutton');
    expect(input).toHaveFocus();
    const move = dialog.getByRole('button', { name: 'Move' });
    for (const value of ['', '0', '1.5', '2', '5']) {
      fireEvent.change(input, { target: { value } });
      expect(move).toBeDisabled();
    }
    fireEvent.change(input, { target: { value: '4' } });
    fireEvent.click(move);
    expect(screen.getByText('Show this plan (4 of 4)')).toBeEnabled();
    expect(saved).toHaveLength(0);
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await screen.findByText('Project priority saved.');
    expect(saved[0].project_order).toEqual(['andromeda', 'a', 'b', 'orion']);
  });

  it('inherits globally by default and allows an explicit rig override', async () => {
    const saved = mount();
    await screen.findByText('Following global order');
    fireEvent.change(screen.getByLabelText('Priority scope'), { target: { value: 'rig' } });
    const inherit = await screen.findByLabelText('Use inherited order');
    expect(inherit).toBeChecked();
    expect(screen.getByRole('button', { name: 'Move Orion from position 2' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Move Orion up' })).toBeDisabled();
    fireEvent.click(inherit);
    fireEvent.click(screen.getByRole('button', { name: 'Move Orion up' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await screen.findByText('Project priority saved.');
    expect(saved[0]).toMatchObject({ scope: 'rig', site_id: 'site', project_order: ['orion', 'andromeda'] });
    fireEvent.click(inherit);
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1].project_order).toBeNull();
  });
  it('keeps a conflicted draft and allows explicit reload', async () => {
    mount(true);
    fireEvent.click(await screen.findByRole('button', { name: 'Move Orion up' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await screen.findByRole('alert');
    expect(screen.getByRole('button', { name: 'Move Orion up' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Reload saved priority' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Move Orion up' })).toBeEnabled());
  });
  it('updates the inherited order when the draft planning site changes', async () => {
    mount();
    server.use(http.get('/api/director/v1/preferences/site/site', () => ok({ ...empty('site', 'site'), project_order: ['orion', 'andromeda'] })));
    await screen.findByText('Following global order');
    fireEvent.change(screen.getByLabelText('Priority scope'), { target: { value: 'rig' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Move Orion down' })).toBeDisabled());
    const first = () => within(screen.getByRole('list', { name: 'Ranked projects' })).getAllByRole('listitem')[0];
    await waitFor(() => expect(first()).toHaveTextContent('Orion'));
    fireEvent.change(screen.getByLabelText('Planning site'), { target: { value: '' } });
    await waitFor(() => expect(first()).toHaveTextContent('Andromeda'));
  });
  it('allows editing the global order before any rig is linked', async () => {
    const saved = mount(false, []);
    fireEvent.click(await screen.findByRole('button', { name: 'Save priority' }));
    await screen.findByText('Project priority saved.');
    expect(saved[0].scope).toBe('global');
  });
  it('sets scheduling defaults for a scope, showing what each empty field inherits', async () => {
    const saved = mount();
    // Global: an empty field falls back to Target Scheduler's own default.
    const globalDefaults = await screen.findByRole('group', { name: 'global scheduling defaults' });
    expect(within(globalDefaults).getByRole('spinbutton', { name: 'Minimum altitude' })).toHaveValue(25);
    expect(within(globalDefaults).getByRole('spinbutton', { name: 'Meridian window' })).toHaveAttribute('placeholder', 'off');
    fireEvent.change(within(globalDefaults).getByRole('spinbutton', { name: 'Dither every' }), { target: { value: '3' } });
    const flats = within(globalDefaults).getByRole('combobox', { name: 'Flats handling' });
    expect(within(flats).getByRole('option', { name: 'Inherit (off)' })).toBeInTheDocument();
    fireEvent.change(flats, { target: { value: '1' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save priority' }));
    await screen.findByText('Project priority saved.');
    expect(saved[0].scheduling).toEqual({ minimum_altitude_degrees: 25, dither_every: 3, flats_handling: 1 });

    // A rig's limits are set in its setup, where Apply writes them.
    fireEvent.change(screen.getByLabelText('Priority scope'), { target: { value: 'rig' } });
    expect(await screen.findByText("This rig's limits are in Rig setup, under Limits and delivery.")).toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'rig scheduling defaults' })).not.toBeInTheDocument();
  });
});
