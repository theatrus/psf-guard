import { type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import { AccessContext, useAccess } from '../../../auth/access';
import { useScopedDbId } from '../../../hooks/useUrlState';
import PlanPage from '../PlanPage';
import LegacyPlanningRedirect from '../LegacyPlanningRedirect';
import type { DirectorPlanLink, DirectorPlanRow } from '../../../api/types';

const ok = (data: unknown) => ({ success: true, data, error: null });
const record = { id: '11111111-1111-4111-8111-111111111111', name: 'M31', revision: 1 };
const enabled = { protocol_version: 1, enabled: true, instance_id: record.id, database_management: true };
/** A plan link as the tests write it; one whose database was not read says so. */
type LinkFixture = Omit<DirectorPlanLink, 'source_unread'> & { source_unread?: boolean };
type RowFixture = Omit<Partial<DirectorPlanRow>, 'links'> & { links?: LinkFixture[] };
const row = (project = record, extra: RowFixture = {}): DirectorPlanRow => ({
  project, progress: null, framing: null, plan: null, activation: null, activation_due: null, ...extra,
  links: (extra.links ?? []).map(link => ({ source_unread: false, ...link })),
});
const list = (rows: DirectorPlanRow[], warnings: string[] = []) => ({ rows, warnings });
/** The display preference module reads storage once and again on a storage
 *  event, so set the density the way another tab would. */
function chooseDensity(density: 'compact' | 'detailed' | null) {
  if (density) localStorage.setItem('psf-guard.display-preferences', JSON.stringify({ libraryDensity: density }));
  else localStorage.removeItem('psf-guard.display-preferences');
  window.dispatchEvent(new StorageEvent('storage', { key: 'psf-guard.display-preferences' }));
}
function Location() {
  const location = useLocation();
  const db = useScopedDbId();
  return <output data-testid="location">{location.search}|scope={db ?? 'global'}</output>;
}
/** A test's own handlers go first: msw matches the first handler it was given. */
function mount(canWrite = true, route = '/plan?db=old-catalog&project=123&plan=nowhere', handlers: Parameters<typeof server.use> = []) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  function Wrapper({ children }: { children: ReactNode }) {
    const access = useAccess();
    return <QueryClientProvider client={client}><AccessContext.Provider value={{ ...access, canWrite }}><MemoryRouter initialEntries={[route]}>{children}<Location /></MemoryRouter></AccessContext.Provider></QueryClientProvider>;
  }
  server.use(
    ...handlers,
    http.get('/api/director/v1/status', () => HttpResponse.json(ok(enabled))),
    http.get('/api/databases', () => HttpResponse.json(ok([{ id: 'c925', name: 'C925' }]))),
    http.get('/api/director/v1/rigs/profiles', () => HttpResponse.json(ok([]))),
    http.get('/api/director/v1/rigs/status', () => HttpResponse.json(ok([]))),
    // Plan thumbnails: a survey image; the panels are drawn from the framing itself.
    http.get('/api/director/v1/sky/cutout', () => HttpResponse.arrayBuffer(new Uint8Array([255, 216, 255]).buffer, { status: 200, headers: { 'content-type': 'image/jpeg' } })),
  );
  render(<Routes><Route path="/plan" element={<PlanPage />} /><Route path="/director" element={<LegacyPlanningRedirect />} /><Route path="/" element={<p>The Library</p>} /></Routes>, { wrapper: Wrapper });
}

describe('plan page', () => {
  afterEach(() => { vi.unstubAllGlobals(); chooseDensity(null); });

  it('sends the old plan list to the Library with its scope, Show and search', async () => {
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([])))));
    mount(true, '/director?db=old-catalog&project=123&directorView=sites&directorShow=done&directorSearch=m3');
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('?db=old-catalog&project=123&show=done&q=m3|scope=global'));
    expect(screen.getByText('The Library')).toBeInTheDocument();
  });

  it('forwards an old workspace link to the plan address and opens the workspace there', async () => {
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row()])))));
    mount(true, `/director?db=old-catalog&project=123&directorProject=${record.id}`);
    expect(await screen.findByRole('heading', { name: 'M31' })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent(`?db=old-catalog&project=123&plan=${record.id}|scope=global`));
    expect(screen.getByRole('link', { name: 'Library' })).toHaveAttribute('href', '/?db=old-catalog&project=123');
  });

  it('rewrites a row address to the plan it belongs to', async () => {
    const rig = { id: '22222222-2222-4222-8222-222222222222', name: 'C925', revision: 1 };
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(record, { links: [{ catalog_slug: 'c925', catalog_name: 'C925', rig, source_project_guid: 'ABCD-1', source_row_id: 7, source_name: 'M31', source_state: 1, earliest_capture_s: null, latest_capture_s: null, targets: [] }] })])))));
    mount(true, '/plan?db=c925&plan=c925:7');
    expect(await screen.findByRole('heading', { name: 'M31' })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('?db=c925&plan=abcd-1|scope=global'));
  });

  it('asks which plan when a GUID has two, as after a detach', async () => {
    const rig = { id: '22222222-2222-4222-8222-222222222222', name: 'C925', revision: 1 };
    const linkOn = (slug: string, row: number) => ({ catalog_slug: slug, catalog_name: slug.toUpperCase(), rig, source_project_guid: 'abcd-1', source_row_id: row, source_name: 'M31', source_state: 1, earliest_capture_s: null, latest_capture_s: null, targets: [], source_unread: false });
    const other = { id: '66666666-6666-4666-8666-666666666666', name: 'M31 on RC51', revision: 1 };
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(record, { links: [linkOn('c925', 7)] }), row(other, { links: [linkOn('rc51', 3)] })])))));
    mount(true, '/plan?plan=abcd-1');
    expect(await screen.findByText('Several plans have this Target Scheduler GUID. Choose a plan.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'M31 on RC51' })).toHaveAttribute('href', `/plan?plan=${other.id}`);
  });

  it('says so when no plan goes by the name in the address', async () => {
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row()])))));
    mount(true, '/plan?db=old-catalog&plan=nowhere');
    expect(await screen.findByRole('alert')).toHaveTextContent('No plan found with that name.');
    expect(screen.getByRole('link', { name: 'Library' })).toHaveAttribute('href', '/?db=old-catalog');
  });

  it('explains a catalog copy and retries without claiming its project lacks a GUID', async () => {
    let listings = 0;
    const warning = 'Review copy: carries the same catalog identity as Images, so it is a copy of that file; it is left out of planning.';
    mount(true, '/plan?db=review&project=7&plan=review:7', [
      http.get('/api/director/v1/plans', () => { listings++; return HttpResponse.json(ok(list([], [warning]))); }),
      http.get('/api/db/review/projects', () => HttpResponse.json(ok([{ id: 7, guid: 'project-guid', name: 'M31' }]))),
    ]);
    expect(await screen.findByText(warning)).toBeInTheDocument();
    const retry = await screen.findByRole('button', { name: 'Retry planning' });
    await waitFor(() => expect(retry).toBeEnabled());
    expect(screen.queryByText('Fill in GUIDs')).not.toBeInTheDocument();
    const before = listings;
    fireEvent.click(retry);
    await waitFor(() => expect(listings).toBeGreaterThan(before));
  });

  it('offers GUID repair only after checking that the source project has no GUID', async () => {
    mount(true, '/plan?db=legacy&project=7&plan=legacy:7', [
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([])))),
      http.get('/api/db/legacy/projects', () => HttpResponse.json(ok([{ id: 7, guid: null, name: 'M31' }]))),
    ]);
    expect(await screen.findByText('Fill in GUIDs')).toBeInTheDocument();
    expect(screen.getByText(/This project has no Target Scheduler GUID/)).toBeInTheDocument();
  });

  it.each([{ ...enabled, enabled: false }, { ...enabled, protocol_version: 2 }])('does not load records when unavailable: %j', async status => {
    const plansCall = vi.fn(() => HttpResponse.json(ok(list([]))));
    mount();
    server.use(http.get('/api/director/v1/status', () => HttpResponse.json(ok(status))), http.get('/api/director/v1/plans', plansCall));
    expect(await screen.findByText('Plans are unavailable on this server.')).toBeInTheDocument();
    expect(plansCall).not.toHaveBeenCalled();
  });
});
