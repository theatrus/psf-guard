import { describe, expect, it } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import type { StackTelescopeSettings as Settings, TelescopeStacking } from '../../../api/types';
import StackTelescopeSettings from '../StackTelescopeSettings';

const option = (label: string, path: string, value: string, recommended = false) => ({
  label, help: `${label} help`, sets: [{ path, value }], recommended,
});

const groups: Settings['groups'] = [
  {
    key: 'telescopes', legend: 'Lights from several telescopes', needs_grades: false,
    control: { kind: 'options', options: [
      option('Fuse', 'telescopes', 'fuse', true), option('Stack together', 'telescopes', 'together'),
    ] },
  },
  {
    key: 'cover', legend: 'Sky in the picture', needs_grades: false,
    applies_when: { path: 'telescopes', equals: 'fuse' },
    control: { kind: 'options', options: [
      option('One frame', 'cover', 'one_frame', true), option('All of it', 'cover', 'all_sky'),
    ] },
  },
];

function ok(stacking: TelescopeStacking) {
  return HttpResponse.json({ success: true, data: { stacking, groups }, error: null, status: 'ready' });
}

function renderSettings() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}><StackTelescopeSettings /></QueryClientProvider>);
}

describe('StackTelescopeSettings', () => {
  it('saves a choice at once, and disables the sky when nothing is fused', async () => {
    let stored: TelescopeStacking = { telescopes: 'fuse', cover: 'one_frame' };
    const saved: TelescopeStacking[] = [];
    server.use(
      http.get('/api/settings/stacking/telescopes', () => ok(stored)),
      http.put('/api/settings/stacking/telescopes', async ({ request }) => {
        stored = (await request.json()) as TelescopeStacking;
        saved.push(stored);
        return ok(stored);
      })
    );
    renderSettings();
    expect(await screen.findByRole('radio', { name: /^Fuse/ })).toBeChecked();

    await userEvent.click(screen.getByRole('radio', { name: /^All of it/ }));
    await waitFor(() => expect(saved).toEqual([{ telescopes: 'fuse', cover: 'all_sky' }]));

    await waitFor(() => expect(screen.getByRole('radio', { name: /^Stack together/ })).toBeEnabled());
    await userEvent.click(screen.getByRole('radio', { name: /^Stack together/ }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toEqual({ telescopes: 'together', cover: 'all_sky' });
    await waitFor(() => expect(screen.getByRole('radio', { name: /^One frame/ })).toBeDisabled());
  });

  it('explains when the settings cannot be loaded', async () => {
    server.use(http.get('/api/settings/stacking/telescopes', () =>
      HttpResponse.json({ success: false, error: 'boom' }, { status: 500 })));
    renderSettings();
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not load the settings');
  });
});
