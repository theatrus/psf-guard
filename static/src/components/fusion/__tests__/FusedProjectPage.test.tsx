import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import type { FusedProjectView, FusionCandidate } from '../../../api/types';
import FusedProjectPage from '../FusedProjectPage';
import FusedProjectsSection from '../FusedProjectsSection';
import { FrameFusion, ProjectFusion } from '../FusionUses';
import { fused, long, proposal, third, wide } from './fixtures';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });

function Where() {
  const { pathname, search } = useLocation();
  return <samp>{pathname}{search}</samp>;
}

function show(element: React.ReactNode, at = '/here') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[at]}>
        <Routes>
          <Route path="/fused" element={<FusedProjectPage />} />
          <Route path="*" element={element} />
        </Routes>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const serve = (view: FusedProjectView) => server.use(http.get('/api/fusion/projects/fused-1', () => ok(view)));

describe('a fused project', () => {
  it('shows each filter, what changed and the rigs it comes from', async () => {
    serve(fused);
    show(null, '/fused?id=fused-1');
    const card = await screen.findByRole('article', { name: 'Field, Ha' });
    expect(within(card).getByText('Out of date')).toBeInTheDocument();
    expect(within(card).getByText('Long rig has a newer stack.')).toBeInTheDocument();
    expect(within(card).getByText('40 frames · 3h 20m')).toBeInTheDocument();
    expect(within(card).getByRole('link', { name: 'Wide rig' })).toHaveAttribute('href', '/stacks?db=wide&project=1&target=11');
    // The lights are filtered by the name that rig gives the filter.
    expect(within(card).getByRole('link', { name: 'H lights of Wide rig' }))
      .toHaveAttribute('href', '/grid?db=wide&project=1&target=11&filter=H');
    expect(within(card).getByText(/75% of the stack · 30 frames · 2h 30m · stars 4.1″ wide/)).toBeInTheDocument();
    // A rig that is gone keeps its name and its part, without links.
    expect(within(card).queryByRole('link', { name: 'Old rig' })).toBeNull();
    expect(within(card).getByText(/covers 60% of the picture/)).toBeInTheDocument();
    expect(within(card).getByRole('link', { name: /linear FITS/ })).toHaveAttribute('href', '/api/fusion/stacks/stack-1/fits');
    expect(within(screen.getByRole('article', { name: 'Field, OIII' })).getByText('Not fused yet')).toBeInTheDocument();
  });

  it('shows the color previews and pictures made of its stacks', async () => {
    serve(fused);
    server.use(
      http.get('/api/db/fusion/projects/12/stack-previews/color', () => ok({
        targets: [{
          target_id: 13, target_name: 'Field', available_roles: ['ha', 'oiii'], ambiguous_roles: [], unmapped_filters: [],
          rgb_available: false, lrgb_available: false, narrowband_palettes: ['hoo'],
        }],
        jobs: [],
      })),
      http.get('/api/db/fusion/studio-documents', () => ok([{
        id: 'picture-1', name: 'My field', project_id: 12, target_id: 13, revision: 2, saved_at: 1_790_000_000,
        saved_by: 'this computer', exports: [],
      }])),
    );
    show(null, '/fused?id=fused-1');
    expect(await screen.findByRole('button', { name: /build/i })).toBeInTheDocument();
    const pictures = await screen.findByRole('region', { name: 'PSF Studio documents' });
    expect(within(pictures).getByRole('heading', { name: 'Field' })).toBeInTheDocument();
    expect(within(pictures).getByRole('link', { name: 'Open in PSF Guard' })).toHaveAttribute(
      'href', '/studio-picture/picture-1?id=fused-1&db=fusion&project=12&revision=2',
    );
    expect(within(pictures).getByRole('link', { name: 'Open in PSF Studio' }).getAttribute('href'))
      .toContain('db=fusion&project=12&target=13&document=picture-1');
  });

  it('opens from a link with its number', async () => {
    serve(fused);
    server.use(http.get('/api/fusion/projects', () => ok([{ project: fused.project, filters: [], exposure_seconds: 0, out_of_date: false }])));
    show(null, '/fused?project=12');
    expect(await screen.findByRole('heading', { name: fused.project.name })).toBeInTheDocument();
    expect(screen.getByText('/fused?id=fused-1')).toBeInTheDocument();
  });

  it('says when no project has the number of a link', async () => {
    server.use(http.get('/api/fusion/projects', () => ok([])));
    show(null, '/fused?project=40');
    expect(await screen.findByRole('heading', { name: 'Fused project not found' })).toBeInTheDocument();
  });

  it('fuses, and offers Stop while it works', async () => {
    let view = fused;
    server.use(http.get('/api/fusion/projects/fused-1', () => ok(view)));
    const fuse = vi.fn(() => {
      view = { ...fused, job: { queued: false, automatic: false, doing: 'Solving Long rig', stopping: false } };
      return ok(null);
    });
    server.use(http.post('/api/fusion/projects/fused-1/fuse', fuse));
    show(null, '/fused?id=fused-1');
    fireEvent.click(await screen.findByRole('button', { name: 'Fuse' }));
    expect(await screen.findByRole('button', { name: 'Stop' })).toBeEnabled();
    expect(screen.getByRole('status')).toHaveTextContent('Solving Long rig');
    expect(fuse).toHaveBeenCalledOnce();
  });

  it('has nothing to fuse when every stack is up to date', async () => {
    serve({ ...fused, channels: [{ ...fused.channels[0], state: 'current', changes: [] }] });
    show(null, '/fused?id=fused-1');
    expect(await screen.findByRole('button', { name: 'Fuse' })).toBeDisabled();
  });

  it('saves a change at the revision it read', async () => {
    serve(fused);
    const saved = vi.fn();
    server.use(http.put('/api/fusion/projects/fused-1', async ({ request }) => {
      saved(await request.json());
      return ok(fused.project);
    }));
    show(null, '/fused?id=fused-1');
    fireEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'North' } });
    fireEvent.change(screen.getByLabelText('Wide rig target for Field'), { target: { value: 'w-2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(saved).toHaveBeenCalledWith({
      revision: 4,
      draft: expect.objectContaining({
        name: 'North',
        targets: [{ id: 'target-1', name: 'Field', members: [{ catalog: 'wide', target: 'w-2' }, { catalog: 'long', target: 'l-1' }] }],
      }),
    });
  });

  it('takes a rig out that cannot be read', async () => {
    const away = { ...long, project_id: undefined, problem: 'The database Long rig is not registered.', targets: [] };
    serve({ ...fused, members: [wide, away], channels: [{ ...fused.channels[0], state: 'kept', changes: [] }] });
    server.use(
      http.get('/api/fusion/candidates', () => ok([{
        catalog: 'third', catalog_name: 'Third rig', project_id: 3, project: 'p-3', project_name: 'North field',
        same_project: true, frames: 5, shared_frames: 0,
      }])),
      http.post('/api/fusion/match', () => ok({
        draft: { ...proposal.draft, members: [wide.member, third.member], targets: [
          { name: 'Field', members: [{ catalog: 'wide', target: 'w-1' }, { catalog: 'third', target: 't-1' }] },
        ] },
        members: [wide, third],
      })),
    );
    show(null, '/fused?id=fused-1');
    expect(await screen.findByRole('button', { name: 'Fuse' })).toHaveAttribute('title', 'A rig cannot be read now');
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    expect(screen.getByLabelText('Long rig target for Field')).toHaveDisplayValue('Cannot be read now');
    fireEvent.click(screen.getByRole('button', { name: 'Change rigs' }));
    expect(screen.getByRole('dialog')).toHaveTextContent('Long rig cannot be read now.');
    fireEvent.click(await screen.findByRole('checkbox', { name: /Third rig/ }));
    fireEvent.click(screen.getByRole('button', { name: 'Match targets' }));
    expect(await screen.findByLabelText('Third rig target for Field')).toHaveDisplayValue('Field');
    expect(screen.getByLabelText('Wide rig target for Field')).toHaveDisplayValue('Field');
    expect(screen.queryByLabelText('Long rig target for Field')).toBeNull();
  });

  it('deletes only after a person confirms, then opens the Library', async () => {
    serve(fused);
    const gone = vi.fn(() => ok(null));
    server.use(http.delete('/api/fusion/projects/fused-1', gone));
    show(null, '/fused?id=fused-1');
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    expect(gone).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(screen.getByText('/')).toBeInTheDocument());
    expect(gone).toHaveBeenCalledOnce();
  });

  it('explains a link to a project that is gone', async () => {
    server.use(http.get('/api/fusion/projects/fused-1', () =>
      HttpResponse.json({ success: false, data: null, error: 'Not found' }, { status: 404 })));
    show(null, '/fused?id=fused-1');
    expect(await screen.findByRole('heading', { name: 'Fused project not found' })).toBeInTheDocument();
  });
});

describe('fusing a project from its Stacks page', () => {
  const candidate: FusionCandidate = {
    catalog: 'long', catalog_name: 'Long rig', project_id: 7, project: 'p-2', project_name: 'North field',
    same_project: true, apart_degrees: 0, frames: 40, shared_frames: 0,
  };
  const page = <ProjectFusion dbId="wide" projectId={1} name="North field" />;

  it('chooses the same project on other rigs, matches, then creates and fuses', async () => {
    const made = vi.fn();
    const fuse = vi.fn(() => ok(null));
    serve(fused);
    server.use(
      http.get('/api/fusion/candidates', () => ok([
        candidate,
        { ...candidate, catalog: 'copy', catalog_name: 'Copy', project_id: 4, shared_frames: 40 },
        { ...candidate, catalog: 'near', catalog_name: 'Near rig', project_id: 9, same_project: false, apart_degrees: 0.25 },
        { ...candidate, catalog: 'old', catalog_name: 'Old rig', project_id: 5, project: undefined },
      ])),
      http.post('/api/fusion/match', async ({ request }) => {
        expect(await request.json()).toEqual({ projects: [{ catalog: 'wide', project_id: 1 }, { catalog: 'long', project_id: 7 }] });
        return ok(proposal);
      }),
      http.post('/api/fusion/projects', async ({ request }) => {
        made(await request.json());
        return ok(fused.project);
      }),
      http.post('/api/fusion/projects/fused-1/fuse', fuse),
    );
    show(page);
    fireEvent.click(await screen.findByRole('button', { name: 'Fuse with other rigs' }));
    expect(screen.getByRole('checkbox', { name: /Long rig/ })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: /Near rig.*15′ away/ })).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: /Old rig.*no GUID/ })).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: /Copy.*40 of the same frames/ })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Match targets' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Create and fuse' }));
    expect(await screen.findByText('/fused?id=fused-1')).toBeInTheDocument();
    expect(made).toHaveBeenCalledWith(proposal.draft);
    expect(fuse).toHaveBeenCalledOnce();
  });

  it('shows nothing when no other rig has the same sky', async () => {
    const asked = vi.fn(() => ok([]));
    server.use(http.get('/api/fusion/candidates', asked));
    show(page);
    await waitFor(() => expect(asked).toHaveBeenCalled());
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('links to the fused project that uses it, from the project and from a frame', async () => {
    const asked = vi.fn();
    server.use(http.get('/api/fusion/uses', ({ request }) => {
      asked(new URL(request.url).searchParams.get('image_id'));
      return ok([{
        project: 'fused-1', name: 'North field', with: [long.member.catalog_name], out_of_date: false,
        stacks: [{ id: 'stack-1', target_name: 'Field', filter: 'Ha' }],
      }]);
    }));
    show(<>{page}<FrameFusion dbId="wide" projectId={1} imageId={33} /></>);
    await waitFor(() => expect(screen.getAllByRole('link', { name: 'North field' })).toHaveLength(2));
    for (const link of screen.getAllByRole('link', { name: 'North field' })) {
      expect(link).toHaveAttribute('href', '/fused?id=fused-1');
    }
    expect(asked.mock.calls.flat().sort()).toEqual(['33', null]);
  });
});

describe("the Library's fused projects", () => {
  const summary = {
    project: fused.project, filters: ['Ha'], exposure_seconds: 12_000, shown: 'stack-1', out_of_date: true,
  };

  it('lists each with its rigs, and follows the search and the database', async () => {
    server.use(http.get('/api/fusion/projects', () => ok([summary])));
    const { unmount } = show(<FusedProjectsSection search="field" database="long" />);
    const link = await screen.findByRole('link', { name: /North field/ });
    expect(link).toHaveAttribute('href', '/fused?id=fused-1');
    expect(link).toHaveTextContent('Wide rig + Long rig');
    expect(link).toHaveTextContent('Out of date');
    unmount();
    show(
      <>
        <FusedProjectsSection search="south" database={null} />
        <FusedProjectsSection search="" database="other" />
      </>,
    );
    await new Promise((done) => setTimeout(done, 50));
    expect(screen.queryByRole('link')).toBeNull();
  });
});
