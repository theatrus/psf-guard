import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import type { FusedProjectSummary, ProjectsTogether } from '../../../api/types';
import PlanFusion, { PlanFusionPill } from '../PlanFusion';
import { fused, long, proposal, third, wide } from './fixtures';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });
const projects = [{ catalog: 'wide', project_id: 1 }, { catalog: 'long', project_id: 7 }];
const summary: FusedProjectSummary = {
  project: fused.project, filters: ['Ha', 'OIII'], exposure_seconds: 12_000, shown: 'stack-1', out_of_date: false,
};
const none: ProjectsTogether = { fused: [], left_out: [], left_out_targets: [] };

const thirdRig = { catalog: 'third', catalog_name: 'Third rig', project_id: 3, guid: 'p-3', dismissed: false };
const east = { name: 'Field east', rigs: ['Wide rig'], sources: [{ catalog: 'wide', guid: 'w-2' }], dismissed: false };

function serve(together: ProjectsTogether) {
  const asked = vi.fn();
  server.use(http.get('/api/fusion/together', ({ request }) => {
    asked(new URL(request.url).searchParams.get('projects'));
    return ok(together);
  }));
  return asked;
}

function show(element: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(<QueryClientProvider client={client}><MemoryRouter>{element}</MemoryRouter></QueryClientProvider>);
}

describe('the fused project of a plan', () => {
  it('fuses the rigs under the plan\'s name, as a mosaic when it has several panels', async () => {
    const asked = serve({
      ...none,
      left_out: [
        { catalog: 'wide', catalog_name: 'Wide rig', project_id: 1, guid: 'p-1', dismissed: false },
        { catalog: 'long', catalog_name: 'Long rig', project_id: 7, guid: 'p-2', dismissed: false },
      ],
    });
    const matched = vi.fn();
    const created = vi.fn();
    const fuse = vi.fn(() => ok(null));
    server.use(
      http.post('/api/fusion/match', async ({ request }) => {
        matched(await request.json());
        return ok({ ...proposal, draft: { ...proposal.draft, mosaic: true } });
      }),
      http.post('/api/fusion/projects', async ({ request }) => { created(await request.json()); return ok(fused.project); }),
      http.post('/api/fusion/projects/fused-1/fuse', fuse),
    );
    show(<PlanFusion projects={projects} name="My plan" mosaic />);
    fireEvent.click(await screen.findByRole('button', { name: 'Fuse these rigs…' }));
    const dialog = await screen.findByRole('dialog');
    expect(asked).toHaveBeenCalledWith('wide:1,long:7');
    expect(matched).toHaveBeenCalledWith({ projects, mosaic: true });
    expect(within(dialog).getByLabelText('Name')).toHaveValue('My plan');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Create and fuse' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(created).toHaveBeenCalledWith(expect.objectContaining({ name: 'My plan', mosaic: true }));
    expect(fuse).toHaveBeenCalledOnce();
  });

  it('adds a rig that the fused project does not have', async () => {
    serve({ fused: [summary], left_out: [thirdRig], left_out_targets: [] });
    const saved = vi.fn();
    server.use(
      http.get('/api/fusion/projects/fused-1', () => ok(fused)),
      http.post('/api/fusion/match', () => ok({
        draft: {
          ...proposal.draft,
          members: [...proposal.draft.members, third.member],
          targets: [{ name: 'Field', members: [...proposal.draft.targets[0].members, { catalog: 'third', target: 't-1' }] }],
        },
        members: [wide, long, third],
      })),
      http.put('/api/fusion/projects/fused-1', async ({ request }) => { saved(await request.json()); return ok(fused.project); }),
      http.post('/api/fusion/projects/fused-1/fuse', () => ok(null)),
    );
    show(<PlanFusion projects={projects} name="My plan" mosaic={false} />);
    expect(await screen.findByText(/The fused project does not have Third rig yet\./)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Add to fused project…' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Save and fuse' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(saved).toHaveBeenCalledWith({
      revision: 4,
      draft: expect.objectContaining({
        name: 'North field',
        targets: [{
          id: 'target-1', name: 'Field',
          members: [{ catalog: 'wide', target: 'w-1' }, { catalog: 'long', target: 'l-1' }, { catalog: 'third', target: 't-1' }],
        }],
      }),
    });
  });

  it('adds nothing while a rig of the fused project cannot be read', async () => {
    serve({ fused: [summary], left_out: [], left_out_targets: [east] });
    server.use(http.get('/api/fusion/projects/fused-1', () => ok({
      ...fused, members: [wide, { ...long, project_id: undefined, targets: [], problem: 'Not registered' }],
    })));
    show(<PlanFusion projects={projects} name="My plan" mosaic />);
    expect(await screen.findByText(/does not have Field east \(Wide rig\) yet\./)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Add to fused project…' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Long rig cannot be read now, so nothing can be added.');
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('stops asking for what a person dismisses, and can still add it', async () => {
    let dismissed = false;
    const sent = vi.fn();
    server.use(
      http.get('/api/fusion/together', () => ok({
        fused: [summary], left_out: [{ ...thirdRig, dismissed }], left_out_targets: [{ ...east, dismissed }],
      })),
      http.post('/api/fusion/projects/fused-1/dismiss', async ({ request }) => {
        sent(await request.json());
        dismissed = true;
        return ok(null);
      }),
      http.get('/api/fusion/projects/fused-1', () => ok(fused)),
      http.post('/api/fusion/match', () => ok({ ...proposal, members: [wide, long, third] })),
    );
    show(<><PlanFusionPill projects={projects} onRigs={() => {}} /><PlanFusion projects={projects} name="My plan" mosaic /></>);
    expect(await screen.findByText(/does not have Third rig and Field east \(Wide rig\) yet\./)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(await screen.findByText(/Left out on purpose: Third rig and Field east \(Wide rig\)\./)).toBeInTheDocument();
    expect(sent).toHaveBeenCalledWith({ sources: [{ catalog: 'third', guid: 'p-3' }, { catalog: 'wide', guid: 'w-2' }] });
    expect(screen.queryByText(/does not have/)).toBeNull();
    expect(screen.getByRole('link', { name: 'Fused project North field: Up to date' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Add to fused project…' }));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('shows why a notice could not be dismissed', async () => {
    serve({ fused: [summary], left_out: [thirdRig], left_out_targets: [] });
    server.use(http.post('/api/fusion/projects/fused-1/dismiss', () => HttpResponse.json(
      { success: false, data: null, error: 'That fused project or stack is no longer there' }, { status: 404 })));
    show(<PlanFusion projects={projects} name="My plan" mosaic={false} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Dismiss' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('no longer there');
    expect(screen.getByText(/does not have Third rig yet\./)).toBeInTheDocument();
  });

  it('links to a complete fused project, and shows nothing for one rig', async () => {
    serve({ ...none, fused: [summary] });
    const { unmount } = show(<><PlanFusionPill projects={projects} onRigs={() => {}} /><PlanFusion projects={projects} name="My plan" mosaic={false} /></>);
    expect(await screen.findByRole('link', { name: 'Fused project North field: Up to date' })).toHaveAttribute('href', '/fused?id=fused-1');
    expect(screen.getByRole('link', { name: 'North field' })).toHaveAttribute('href', '/fused?id=fused-1');
    expect(screen.queryByRole('button')).toBeNull();
    unmount();

    const asked = serve(none);
    show(<PlanFusion projects={projects.slice(0, 1)} name="My plan" mosaic={false} />);
    await waitFor(() => expect(asked).toHaveBeenCalled());
    expect(screen.queryByRole('region')).toBeNull();
  });

  it('leads from the summary to the rigs when something is left out', async () => {
    serve({ fused: [summary], left_out: [thirdRig], left_out_targets: [] });
    const onRigs = vi.fn();
    show(<PlanFusionPill projects={projects} onRigs={onRigs} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Fused · Incomplete' }));
    expect(onRigs).toHaveBeenCalledOnce();
  });
});
