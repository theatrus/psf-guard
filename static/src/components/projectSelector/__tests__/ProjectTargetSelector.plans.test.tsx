import { describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router-dom';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import ProjectTargetSelector from '../ProjectTargetSelector';

// Two plans no database takes yet, the first with its workspace open; a plan
// with frames on Askar and none on Ultracat; one with frames on Askar only;
// and one Closed on Ultracat before any frame.
const { rows } = vi.hoisted(() => {
  const link = (catalog_slug: string, catalog_name: string, source_row_id: number | null, source_state = 1) => ({ catalog_slug, catalog_name, source_row_id, source_state });
  return {
    rows: [
      { project: { id: 7, name: 'Veil mosaic' }, links: [] },
      { project: { id: 8, name: 'Pelican wide' }, links: [] },
      { project: { id: 9, name: 'Propeller Nebula' }, links: [link('askar', 'Askar', 6), link('ultracat', 'Ultracat', 20)] },
      { project: { id: 10, name: 'Sh2 86' }, links: [link('askar', 'Askar', 5)] },
      { project: { id: 11, name: 'Old plan' }, links: [link('ultracat', 'Ultracat', 21, 3)] },
    ],
  };
});

vi.mock('../../header/useCurrentPlan', () => {
  const plans = {
    enabled: true,
    instanceId: 'test',
    rows,
    planFor: () => null,
    hrefFor: () => '/plan?plan=veil',
    loading: false,
    error: false,
  };
  return {
    usePlans: () => plans,
    useCurrentPlan: () => ({ ...plans, current: rows[0] }),
  };
});

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null, status: 'ready' });
}

function renderAt(route: string) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={[route]}>{children}</MemoryRouter>
      </QueryClientProvider>
    );
  }
  return render(<ProjectTargetSelector />, { wrapper: Wrapper });
}

describe('plans in the project picker', () => {
  it('starts a new plan from the picker in a dialog, closing the picker', async () => {
    server.use(http.get('/api/databases', () => ok([])));
    renderAt('/');
    await userEvent.click(document.querySelector('#scope-select')!);
    await userEvent.click(await screen.findByRole('button', { name: /New plan/ }));
    expect(screen.queryByRole('dialog', { name: 'Choose a project or target' })).not.toBeInTheDocument();
    const dialog = await screen.findByRole('dialog', { name: 'New plan' });
    expect(within(dialog).getByLabelText('Plan name')).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'New plan' })).not.toBeInTheDocument();
    // Focus goes back to the picker's button, not to the top of the page.
    expect(document.querySelector('#scope-select')).toHaveFocus();
  });
  it('marks the plan whose workspace is open as current', async () => {
    server.use(http.get('/api/databases', () => ok([])));
    renderAt('/plan?plan=veil');
    await userEvent.click(document.querySelector('#scope-select')!);
    expect(await screen.findByRole('button', { name: /Veil mosaic/ })).toHaveAttribute('aria-current', 'true');
    expect(screen.getByRole('button', { name: /Pelican wide/ })).not.toHaveAttribute('aria-current');
  });
  it('lists plans activated on a rig with no frames yet, and plans on no rig', async () => {
    const project = (id: number, name: string) => ({ id, profile_id: 'p', profile_name: 'p', name, display_name: name, description: null, has_files: true, state: 1, latest_image_date: 1_705_352_400 });
    server.use(
      http.get('/api/databases', () => ok([{ id: 'askar', name: 'Askar', path: '/askar.sqlite' }, { id: 'ultracat', name: 'Ultracat', path: '/ultracat.sqlite' }])),
      http.get('/api/db/askar/projects', () => ok([project(5, 'Sh2 86'), project(6, 'Propeller Nebula')])),
      http.get('/api/db/ultracat/projects', () => ok([])),
    );
    renderAt('/');
    const trigger = document.querySelector<HTMLButtonElement>('#scope-select')!;
    await vi.waitFor(() => expect(trigger).not.toBeDisabled());
    await userEvent.click(trigger);
    const waiting = await screen.findByRole('region', { name: 'Plans waiting for frames' });
    expect(within(waiting).getByRole('button', { name: /Propeller Nebula/ })).toHaveTextContent('No frames on Ultracat');
    expect(within(waiting).getByRole('button', { name: /Veil mosaic/ })).toHaveTextContent('Not on any rig');
    expect(within(waiting).queryByRole('button', { name: /Sh2 86/ })).not.toBeInTheDocument();
    expect(within(waiting).queryByRole('button', { name: /Old plan/ })).not.toBeInTheDocument();
  });

  it('lists no linked plan while a database is still reading its files', async () => {
    server.use(
      http.get('/api/databases', () => ok([{ id: 'askar', name: 'Askar', path: '/askar.sqlite' }, { id: 'ultracat', name: 'Ultracat', path: '/ultracat.sqlite' }])),
      http.get('/api/db/askar/projects', () => HttpResponse.json({ success: true, data: null, error: null, status: 'loading' })),
      http.get('/api/db/ultracat/projects', () => ok([])),
    );
    renderAt('/');
    const trigger = document.querySelector<HTMLButtonElement>('#scope-select')!;
    await vi.waitFor(() => expect(trigger).not.toBeDisabled(), { timeout: 15_000 });
    await userEvent.click(trigger);
    const waiting = await screen.findByRole('region', { name: 'Plans waiting for frames' });
    expect(within(waiting).getByRole('button', { name: /Veil mosaic/ })).toBeInTheDocument();
    expect(within(waiting).queryByRole('button', { name: /Propeller Nebula/ })).not.toBeInTheDocument();
    expect(within(waiting).queryByRole('button', { name: /Sh2 86/ })).not.toBeInTheDocument();
  }, 20_000);
  it('lists fused projects, finds them by a rig, and shows the one that is open', async () => {
    const member = (catalog: string, catalog_name: string) => ({ catalog, catalog_name, project: catalog, project_name: 'x' });
    server.use(
      http.get('/api/databases', () => ok([])),
      http.get('/api/fusion/projects', () => ok([{
        project: { id: 'f1', number: 1, revision: 1, name: 'Fused veil', cover: 'one_frame', mosaic: false, targets: [], members: [member('wide', 'Wide rig'), member('long', 'Long rig')] },
        filters: ['Ha'], exposure_seconds: 60, shown: 'stack', out_of_date: false,
      }])),
    );
    renderAt('/fused?id=f1');
    const trigger = document.querySelector<HTMLButtonElement>('#scope-select')!;
    await vi.waitFor(() => expect(trigger).toHaveTextContent('Fused veil'));
    expect(trigger).toHaveTextContent('Fused · 2 rigs');
    await userEvent.click(trigger);
    const section = await screen.findByRole('region', { name: 'Fused projects' });
    expect(within(section).getByRole('button', { name: /Fused veil/ })).toHaveAttribute('aria-current', 'true');
    const search = screen.getByRole('searchbox');
    await userEvent.type(search, 'long rig');
    expect(screen.getByRole('button', { name: /Fused veil/ })).toBeInTheDocument();
    await userEvent.clear(search);
    await userEvent.type(search, 'nothing here');
    expect(screen.queryByRole('button', { name: /Fused veil/ })).toBeNull();
    expect(screen.getByText(/No projects or targets match/)).toBeInTheDocument();
  });
});
