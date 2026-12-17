import { type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import { AccessContext, useAccess } from '../../../auth/access';
import LibraryPlans from '../../director/LibraryPlans';
import type { LibraryShow } from '../libraryShow';
import type { DirectorPlanLink, DirectorPlanRow } from '../../../api/types';

const ok = (data: unknown) => ({ success: true, data, error: null });
const record = { id: '11111111-1111-4111-8111-111111111111', name: 'M31', revision: 1 };
const rig = { id: '22222222-2222-4222-8222-222222222222', name: 'C925', revision: 1 };
const enabled = { protocol_version: 1, enabled: true, instance_id: record.id, database_management: true };
/** A plan link as the tests write it; one whose database was not read says so. */
type LinkFixture = Omit<DirectorPlanLink, 'source_unread'> & { source_unread?: boolean };
type RowFixture = Omit<Partial<DirectorPlanRow>, 'links'> & { links?: LinkFixture[] };
const row = (project = record, extra: RowFixture = {}): DirectorPlanRow => ({
  project, progress: null, framing: null, plan: null, activation: null, activation_due: null, ...extra,
  links: (extra.links ?? []).map(link => ({ source_unread: false, ...link })),
});
const list = (rows: DirectorPlanRow[], warnings: string[] = []) => ({ rows, warnings });

/** Where New plan went, and the navigation state it sent. */
function OpenedPlan() {
  const location = useLocation();
  return <p data-testid="opened">{`${location.pathname}${location.search}`} {JSON.stringify(location.state)}</p>;
}

function mount(canWrite = true, props: { search?: string; show?: LibraryShow; listed?: Set<string>; dbFilter?: string } = {}, status: unknown = enabled) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  function Wrapper({ children }: { children: ReactNode }) {
    const access = useAccess();
    return <QueryClientProvider client={client}><AccessContext.Provider value={{ ...access, canWrite }}><MemoryRouter initialEntries={['/?db=c925&project=3']}>
      <Routes><Route path="/" element={children} /><Route path="/plan" element={<OpenedPlan />} /></Routes>
    </MemoryRouter></AccessContext.Provider></QueryClientProvider>;
  }
  server.use(http.get('/api/director/v1/status', () => HttpResponse.json(ok(status))));
  return render(<LibraryPlans search={props.search ?? ''} show={props.show ?? 'all'} listed={props.listed ?? new Set()} dbFilter={props.dbFilter} />, { wrapper: Wrapper });
}

describe("The Library's plans with nothing captured yet", () => {
  it('creates with the same UUID after an ambiguous failure, trims names, and opens the plan', async () => {
    const requests: { id: string; name: string }[] = [];
    let committed = false;
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list(committed ? [row({ ...record, ...requests[0] })] : [])))),
      http.post('/api/director/v1/projects', async ({ request }) => {
        requests.push(await request.json() as { id: string; name: string });
        committed = true;
        return requests.length === 1 ? HttpResponse.error() : HttpResponse.json(ok({ ...requests[0], revision: 1 }));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'New plan' }));
    const dialog = await screen.findByRole('dialog', { name: 'New plan' });
    await waitFor(() => expect(screen.getByLabelText('Plan name')).toHaveFocus());
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: '  Sky survey  ' } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Create plan' }));
    expect(await within(dialog).findByRole('alert')).toHaveTextContent('Network Error');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Create plan' }));
    expect(await screen.findByTestId('opened')).toHaveTextContent(`/plan?db=c925&project=3&plan=${requests[0].id} {"newPlan":true}`);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(requests).toHaveLength(2);
    expect(requests[0]).toEqual(requests[1]);
    expect(requests[0].name).toBe('Sky survey');
    expect(requests[0].id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  });

  it('gives a renamed retry a new UUID, since the server refuses an id under another name', async () => {
    const requests: { id: string; name: string }[] = [];
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list(requests.length > 1 ? [row({ ...record, ...requests[1] })] : [])))),
      http.post('/api/director/v1/projects', async ({ request }) => {
        requests.push(await request.json() as { id: string; name: string });
        return requests.length === 1 ? HttpResponse.error() : HttpResponse.json(ok({ ...requests[1], revision: 1 }));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'New plan' }));
    const dialog = await screen.findByRole('dialog', { name: 'New plan' });
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: 'Sky survey' } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Create plan' }));
    expect(await within(dialog).findByRole('alert')).toHaveTextContent('Network Error');
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: 'Heart survey' } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Create plan' }));
    expect(await screen.findByTestId('opened')).toHaveTextContent(`plan=${requests[1].id} `);
    expect(requests.map(request => request.name)).toEqual(['Sky survey', 'Heart survey']);
    expect(requests[1].id).not.toBe(requests[0].id);
  });

  it('keeps a stale rename draft until canceled and reloads the current revision', async () => {
    let current = record;
    const updates: unknown[] = [];
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(current)])))),
      http.patch('/api/director/v1/projects/:id', async ({ request, params }) => {
        expect(params.id).toBe(record.id);
        const body = await request.json() as { expected_revision: number; name: string };
        updates.push(body);
        if (body.expected_revision !== current.revision) return HttpResponse.json({ error: 'Revision conflict; reload before retrying' }, { status: 409 });
        current = { ...current, name: body.name, revision: current.revision + 1 };
        return HttpResponse.json(ok(current));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'Rename M31' }));
    current = { ...record, name: 'Changed elsewhere', revision: 2 };
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: 'Andromeda' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Revision conflict');
    expect(screen.getByLabelText('Plan name')).toHaveValue('Andromeda');
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByRole('button', { name: 'Refresh plans' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Rename Changed elsewhere' }));
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: 'Andromeda' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Renamed Andromeda.')).toBeInTheDocument();
    expect(updates).toEqual([{ name: 'Andromeda', expected_revision: 1 }, { name: 'Andromeda', expected_revision: 2 }]);
  });

  it('rejects overlong multibyte names before sending them', async () => {
    const create = vi.fn(() => HttpResponse.json(ok(record)));
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([])))), http.post('/api/director/v1/projects', create));
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'New plan' }));
    fireEvent.change(screen.getByLabelText('Plan name'), { target: { value: 'é'.repeat(300) } });
    fireEvent.click(screen.getByRole('button', { name: 'Create plan' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('512 UTF-8 bytes');
    expect(create).not.toHaveBeenCalled();
  });

  it('lists plans the Library has no row for, narrowed by search and Show', async () => {
    const linked = row({ ...record, id: '33333333-3333-4333-8333-333333333333', name: 'Linked' }, { links: [{ catalog_slug: 'c925', catalog_name: 'C925', rig, source_project_guid: 'g', source_row_id: 7, source_name: 'Linked', source_state: 1, earliest_capture_s: null, latest_capture_s: null, targets: [] }] });
    const framed = row({ ...record, id: '44444444-4444-4444-8444-444444444444', name: 'Pelican' }, { framing: { source: 'draft', revision: 1, target_name: 'IC 5070', panels: 1, panel_rig_id: null, center: null, position_angle_degrees: 0, panel: null, mosaic: { rows: 1, columns: 1, overlap_percent: 20 }, survey_id: 'dss2_color', extent: null } as unknown as DirectorPlanRow['framing'] });
    const waitingLinked = row({ ...record, id: '55555555-5555-4555-8555-555555555555', name: 'Waiting' }, { links: [{ catalog_slug: 'c925', catalog_name: 'C925', rig, source_project_guid: 'w', source_row_id: 8, source_name: 'Waiting', source_state: 2, earliest_capture_s: null, latest_capture_s: null, targets: [] }] });
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(), linked, framed, waitingLinked], ['Odd file: has no Target Scheduler project table'])))));
    // The Library has a row for Linked (it has frames) but none for Waiting.
    const view = mount(false, { listed: new Set(['c925:7']) });
    expect(await screen.findByRole('link', { name: 'Open M31' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open Pelican' })).toBeInTheDocument();
    expect(screen.getByText('Framed')).toBeInTheDocument();
    expect(screen.getAllByText('Not linked to any database')).toHaveLength(2);
    expect(screen.queryByRole('link', { name: 'Open Linked' })).not.toBeInTheDocument();
    // A plan activated on a rig that has captured nothing waits here with its rig and state.
    const waiting = screen.getAllByTestId('plan-row').find(item => item.textContent?.includes('Waiting'))!;
    expect(waiting).toHaveTextContent('C925');
    expect(waiting).toHaveTextContent('Inactive');
    expect(waiting).toHaveTextContent('No frames yet');
    expect(screen.getByRole('alert')).toHaveTextContent('Odd file: has no Target Scheduler project table');
    // A viewer sees plans but cannot start or rename one.
    expect(screen.queryByRole('button', { name: /New plan|Rename/ })).not.toBeInTheDocument();
    const listed = new Set(['c925:7']);
    view.rerender(<LibraryPlans search="peli" show="all" listed={listed} />);
    expect(screen.queryByRole('link', { name: 'Open M31' })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open Pelican' })).toBeInTheDocument();
    // Show applies to the rigs' states: Inactive keeps Waiting and drops plans without a database.
    view.rerender(<LibraryPlans search="" show="inactive" listed={listed} />);
    expect(screen.queryByRole('link', { name: 'Open Pelican' })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open Waiting' })).toBeInTheDocument();
    view.rerender(<LibraryPlans search="" show="unlinked" listed={listed} />);
    expect(screen.queryByRole('link', { name: 'Open Waiting' })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open Pelican' })).toBeInTheDocument();
  });

  it('lists a plan for a filtered rig with no frames when another rig has frames', async () => {
    const ultracat = { ...rig, id: '66666666-6666-4666-8666-666666666666', name: 'Ultracat' };
    const link = (catalog_slug: string, catalog_name: string, linkRig: typeof rig, source_row_id: number) => ({ catalog_slug, catalog_name, rig: linkRig, source_project_guid: catalog_slug, source_row_id, source_name: 'Propeller', source_state: 1, earliest_capture_s: null, latest_capture_s: null, targets: [] });
    const propeller = row({ ...record, id: '77777777-7777-4777-8777-777777777777', name: 'Propeller' }, { links: [link('askar', 'Askar', rig, 6), link('ultracat', 'Ultracat', ultracat, 20)] });
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([propeller])))));
    // Askar has frames, so the Library has its row; Ultracat has none.
    const listed = new Set(['askar:6']);
    const view = mount(false, { listed, dbFilter: 'ultracat' });
    expect(await screen.findByRole('link', { name: 'Open Propeller' })).toBeInTheDocument();
    // Without the filter, or filtered to Askar, the Askar row stands for the plan.
    view.rerender(<LibraryPlans search="" show="all" listed={listed} />);
    await waitFor(() => expect(screen.queryByRole('link', { name: 'Open Propeller' })).not.toBeInTheDocument());
    view.rerender(<LibraryPlans search="" show="all" listed={listed} dbFilter="askar" />);
    expect(screen.queryByRole('link', { name: 'Open Propeller' })).not.toBeInTheDocument();
  });

  it('leaves linked plans out when a database could not be read', async () => {
    const waitingLinked = row({ ...record, id: '55555555-5555-4555-8555-555555555555', name: 'Waiting' }, { links: [{ catalog_slug: 'c925', catalog_name: 'C925', rig, source_project_guid: 'w', source_row_id: 8, source_name: 'Waiting', source_state: 1, earliest_capture_s: null, latest_capture_s: null, targets: [] }] });
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(), waitingLinked])))));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    server.use(http.get('/api/director/v1/status', () => HttpResponse.json(ok(enabled))));
    render(<QueryClientProvider client={client}><MemoryRouter><LibraryPlans search="" show="all" listed={new Set()} incomplete /></MemoryRouter></QueryClientProvider>);
    expect(await screen.findByRole('link', { name: 'Open M31' })).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Open Waiting' })).not.toBeInTheDocument();
    expect(screen.getByText('Some databases could not be read, so their plans are left out here.')).toBeInTheDocument();
  });

  it('recovers a failed listing without leaving a false empty state', async () => {
    let fail = true;
    server.use(http.get('/api/director/v1/plans', () => fail
      ? HttpResponse.json({ error: 'Director metadata operation failed; see server logs' }, { status: 500 })
      : HttpResponse.json(ok(list([row()])))));
    mount();
    expect(await screen.findByRole('alert')).toHaveTextContent('failed');
    expect(screen.queryByText('Every plan has frames.')).not.toBeInTheDocument();
    fail = false;
    fireEvent.click(screen.getByRole('button', { name: 'Refresh plans' }));
    await waitFor(() => expect(screen.getByText('M31')).toBeInTheDocument());
  });

  it('waits through a busy answer instead of showing it as an error', async () => {
    let calls = 0;
    server.use(http.get('/api/director/v1/plans', () => ++calls === 1
      ? HttpResponse.json({ error: 'Director is busy. Try again in a moment.' }, { status: 503 })
      : HttpResponse.json(ok(list([row()])))));
    mount();
    expect(await screen.findByText('M31', {}, { timeout: 6000 })).toBeInTheDocument();
    expect(calls).toBe(2);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('stays out of the Library when Planning is off', async () => {
    const plansCall = vi.fn(() => HttpResponse.json(ok(list([row()]))));
    server.use(http.get('/api/director/v1/plans', plansCall));
    const view = mount(true, {}, { ...enabled, enabled: false });
    await new Promise(resolve => setTimeout(resolve, 50));
    expect(view.container).toBeEmptyDOMElement();
    expect(plansCall).not.toHaveBeenCalled();
  });

  const closedLink = (slug: string, id: number, state: number) => ({ catalog_slug: slug, catalog_name: slug.toUpperCase(), rig, source_project_guid: `g${id}`, source_row_id: id, source_name: 'M31', source_state: state, earliest_capture_s: null, latest_capture_s: null, targets: [] });

  it('reopens a plan Closed on every rig as Inactive on each rig', async () => {
    const closed = row(record, { links: [closedLink('c925', 3, 3), closedLink('redcat', 4, 3)] });
    const writes: string[] = [];
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list(writes.length === 2 ? [] : [closed])))),
      http.put('/api/db/:dbId/projects/:projectId', async ({ request, params }) => {
        writes.push(`${params.dbId}:${params.projectId}=${(await request.json() as { state: number }).state}`);
        return HttpResponse.json(ok({ updated: true }));
      }),
    );
    mount(true, { show: 'closed' });
    fireEvent.click(await screen.findByRole('button', { name: 'Reopen M31' }));
    const notice = await screen.findByText('M31 is now Inactive on C925 and REDCAT.');
    // The row leaves the Closed list, so focus moves to the notice.
    expect(notice).toHaveFocus();
    expect(writes.sort()).toEqual(['c925:3=2', 'redcat:4=2']);
    await waitFor(() => expect(screen.queryByRole('link', { name: 'Open M31' })).not.toBeInTheDocument());
  });

  it('reports a rig that could not reopen and offers Reopen again there', async () => {
    let links = [closedLink('c925', 3, 3), closedLink('redcat', 4, 3)];
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(record, { links })])))),
      http.put('/api/db/:dbId/projects/:projectId', ({ params }) => {
        if (params.dbId === 'redcat') return HttpResponse.json({ success: false, data: null, error: 'database is locked' }, { status: 500 });
        links = [closedLink('c925', 3, 2), closedLink('redcat', 4, 3)];
        return HttpResponse.json(ok({ updated: true }));
      }),
    );
    const view = mount(true, { show: 'closed' });
    fireEvent.click(await screen.findByRole('button', { name: 'Reopen M31' }));
    expect(await screen.findByRole('status')).toHaveTextContent(
      'M31 is now Inactive on C925. Could not reopen it on REDCAT: database is locked');
    // No longer Closed on every rig, the plan shows under All, where Reopen
    // tries the rig that is still Closed.
    view.rerender(<LibraryPlans search="" show="all" listed={new Set()} />);
    expect(await screen.findByRole('button', { name: 'Reopen M31' })).toHaveAttribute(
      'title', expect.stringContaining('Inactive on REDCAT, where it is Closed'));
  });

  it('offers Reopen to writers only', async () => {
    server.use(http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list([row(record, { links: [closedLink('c925', 3, 3)] })])))));
    const view = mount(false, { show: 'closed' });
    expect(await screen.findByRole('link', { name: 'Open M31' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Reopen M31' })).not.toBeInTheDocument();
    view.unmount();
    mount(true, { show: 'closed' });
    expect(await screen.findByRole('button', { name: 'Reopen M31' })).toBeInTheDocument();
  });

  it('offers Delete only to editors on a server that allows database changes, and reports it', async () => {
    let gone = false;
    server.use(
      http.get('/api/director/v1/plans', () => HttpResponse.json(ok(list(gone ? [] : [row()])))),
      http.get('/api/info', () => HttpResponse.json(ok({ version: 't', cache_directory: '/tmp', allow_database_management: true }))),
      http.get(`/api/director/v1/projects/${record.id}/deletion`, () => HttpResponse.json(ok({ name: 'M31', databases: [], refusal: null }))),
      http.post(`/api/director/v1/projects/${record.id}/deletion`, () => {
        gone = true;
        return HttpResponse.json(ok({ state: 'deleted', name: 'M31', databases: [] }));
      }),
    );
    const view = mount(false);
    expect(await screen.findByRole('link', { name: 'Open M31' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Delete M31' })).not.toBeInTheDocument();
    view.unmount();
    mount(true);
    fireEvent.click(await screen.findByRole('button', { name: 'Delete M31' }));
    await screen.findByText('its Framing, Exposures and Priority settings, and its activation record');
    fireEvent.click(screen.getByRole('button', { name: 'Delete plan' }));
    const notice = await screen.findByText('Deleted the plan M31.');
    await waitFor(() => expect(notice).toHaveFocus());
    await waitFor(() => expect(screen.queryByRole('link', { name: 'Open M31' })).not.toBeInTheDocument());
  });
});
