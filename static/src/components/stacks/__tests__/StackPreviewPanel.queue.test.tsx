import { describe, expect, it } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router-dom';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import StackPreviewPanel from '../StackPreviewPanel';

const images = [
  { id: 1, target_id: 42, target_name: 'Sh2 86', filter_name: 'Ha', grading_status: 1 },
  { id: 2, target_id: 42, target_name: 'Sh2 86', filter_name: 'Ha', grading_status: 1 },
  { id: 3, target_id: 42, target_name: 'Sh2 86', filter_name: 'OIII', grading_status: 1 },
  { id: 4, target_id: 42, target_name: 'Sh2 86', filter_name: 'OIII', grading_status: 1 },
];

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <MemoryRouter><QueryClientProvider client={queryClient}>{children}</QueryClientProvider></MemoryRouter>;
  };
}

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null, status: 'ready' });
}

function group(index: number, filter: string, state: string, imageIds: number[]) {
  return {
    index,
    target_id: 42,
    target_name: 'Sh2 86',
    filter_name: filter,
    state,
    phase: state === 'running' ? 'stacking' : state,
    total_candidates: imageIds.length,
    eligible_frames: imageIds.length,
    quality_excluded: 0,
    missing_files: 0,
    processed_frames: state === 'running' ? 1 : 0,
    accepted_frames: state === 'running' ? 1 : 0,
    rejected_frames: 0,
    output_channels: 1,
    reference_image_id: imageIds[0],
    total_exposure_seconds: 0,
    preview_url: null,
    fits_url: null,
    error: null,
    calibration: {
      state: 'none',
      bias_frames: 0,
      dark_frames: 0,
      dark_flat_frames: 0,
      flat_frames: 0,
      warning: null,
    },
    input_images: imageIds.map((id) => ({ image_id: id, grading_status: 1 })),
    frames: [],
  };
}

function job(jobId: string, created: number, state: string, groups: unknown[]) {
  return {
    schema_version: 2,
    job_id: jobId,
    database_id: 'test',
    project_id: 1,
    state,
    accepted_only: false,
    created_unix_seconds: created,
    artifact_revision: `rev-${jobId}`,
    cache_version: 7,
    stacking_version: '0.3.0',
    groups,
    error: null,
  };
}

describe('StackPreviewPanel exposure groups', () => {
  it('keeps same-filter cards, progress, and calibration overrides independent', async () => {
    const short = { key: 'short', label: '30 s', min_seconds: 30, max_seconds: 30 };
    const long = { key: 'long', label: '300 s', min_seconds: 300, max_seconds: 300 };
    const inputs = images.map((image, index) => ({
      ...image, filter_name: 'Ha', exposure_group: index < 2 ? short : long,
    }));
    let submitted: Record<string, unknown> | undefined;
    const started = job('split', 100, 'running', [
      { ...group(0, 'Ha', 'running', [1, 2]), exposure_group: short },
      { ...group(1, 'Ha', 'queued', [3, 4]), exposure_group: long },
    ]);
    server.use(
      http.get('/api/stack-activity', () => ok({ schema_version: 1, active: [] })),
      http.get('/api/db/test/projects/1/stack-previews/latest', () => ok({ groups: [] })),
      http.get('/api/db/test/projects/1/stack-previews/color', () => ok({ targets: [], jobs: [] })),
      http.post('/api/db/test/projects/1/stack-previews/channels', async ({ request }) => {
        submitted = await request.json() as Record<string, unknown>;
        return ok([started]);
      }),
      http.get('/api/db/test/projects/1/stack-previews/split', () => ok(started)),
    );
    const view = render(<StackPreviewPanel dbId="test" projectId={1} images={inputs}
      selectionSource="visible" onOpenImage={() => undefined} />, { wrapper: wrapper() });
    expect(await screen.findAllByRole('button', { name: 'Build channel' })).toHaveLength(2);
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Sh2 86 Ha · 30 s calibration' }), 'off');
    expect(screen.getByRole('combobox', { name: 'Sh2 86 Ha · 300 s calibration' })).toHaveValue('');
    await userEvent.click(screen.getByRole('button', { name: 'Build stacks' }));
    await waitFor(() => expect(submitted?.calibration_overrides).toEqual([
      { target_id: 42, filter_name: 'Ha', exposure_group_key: 'short', calibration: 'off' },
    ]));
    await waitFor(() => expect(view.container.querySelectorAll('.stack-preview-card')).toHaveLength(2));
    expect(view.container.querySelector('[data-exposure-group="short"]')).toHaveTextContent('running');
    expect(view.container.querySelector('[data-exposure-group="long"]')).toHaveTextContent('queued');
    window.localStorage.removeItem('psf-guard.stack-calibration-overrides');
  });
});

describe('StackPreviewPanel manual queue', () => {
  it('asks the server for one build per channel, with the color defaults', async () => {
    let body: { image_ids: number[]; color_defaults?: { input_stretches: Record<string, unknown> } } | undefined;
    const jobs: Record<string, unknown> = {
      'job-ha': job('job-ha', 101, 'running', [group(0, 'Ha', 'running', [1, 2])]),
      'job-oiii': job('job-oiii', 102, 'queued', [group(0, 'OIII', 'queued', [3, 4])]),
    };
    server.use(
      http.get('/api/stack-activity', () => ok({ schema_version: 1, active: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/latest', () => ok({ groups: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/color', () => ok({ targets: [], jobs: [] })),
      http.post('/api/db/:dbId/projects/:projectId/stack-previews/channels', async ({ request }) => {
        body = (await request.json()) as typeof body;
        return ok([jobs['job-ha'], jobs['job-oiii']]);
      }),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/:jobId', ({ params }) =>
        ok(jobs[params.jobId as string])
      ),
    );
    const view = render(<StackPreviewPanel dbId="test" projectId={1} images={images}
      selectionSource="visible" onOpenImage={() => undefined} />, { wrapper: wrapper() });
    await userEvent.click(await screen.findByRole('button', { name: 'Build stacks' }));
    await waitFor(() => expect(body?.image_ids).toEqual([1, 2, 3, 4]));
    expect(Object.keys(body?.color_defaults?.input_stretches ?? {})).toEqual(
      expect.arrayContaining(['luminance', 'red', 'green', 'blue', 'ha', 'oiii', 'sii'])
    );
    // Both channel builds are watched: one runs, the other waits its turn.
    await waitFor(() => expect(view.container.querySelectorAll('.stack-group-state.running')).toHaveLength(1));
    expect(view.container.querySelectorAll('.stack-group-state.queued')).toHaveLength(1);
  });

  it('shows a build being prepared at once, then follows the builds it became', async () => {
    const jobs: Record<string, unknown> = {
      asked: { ...job('asked', 100, 'preparing', []), preparing: '4 frames' },
      'job-ha': job('job-ha', 101, 'running', [group(0, 'Ha', 'running', [1, 2])]),
      'job-oiii': job('job-oiii', 102, 'queued', [group(0, 'OIII', 'queued', [3, 4])]),
    };
    let prepared = false;
    server.use(
      http.get('/api/stack-activity', () => ok({ schema_version: 1, active: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/latest', () => ok({ groups: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/color', () => ok({ targets: [], jobs: [] })),
      http.post('/api/db/:dbId/projects/:projectId/stack-previews/channels', () =>
        HttpResponse.json({ success: true, data: [jobs.asked], error: null, status: 'ready' }, { status: 202 })
      ),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/:jobId', ({ params }) => {
        if (params.jobId === 'asked' && prepared) {
          return ok({ ...job('asked', 100, 'replaced', []), replaced_by: ['job-ha', 'job-oiii'] });
        }
        return ok(jobs[params.jobId as string]);
      }),
    );
    const view = render(<StackPreviewPanel dbId="test" projectId={1} images={images}
      selectionSource="visible" onOpenImage={() => undefined} />, { wrapper: wrapper() });
    await userEvent.click(await screen.findByRole('button', { name: 'Build stacks' }));
    // In line at once, while the server reads its frames.
    expect(await screen.findByRole('button', { name: 'Preparing…' })).toBeDisabled();
    expect(view.container.querySelector('.stack-preview-state')).toHaveTextContent('preparing');
    prepared = true;
    // Prepared into one build per channel: both are followed.
    await waitFor(() => expect(view.container.querySelectorAll('.stack-group-state.running')).toHaveLength(1), {
      timeout: 4000,
    });
    expect(view.container.querySelectorAll('.stack-group-state.queued')).toHaveLength(1);
    expect(screen.queryByRole('button', { name: 'Preparing…' })).toBeNull();
    expect(view.container.querySelector('.stack-preview-state')).toHaveTextContent('running');
  });

  it('lets go of a build the server no longer keeps, without an error', async () => {
    server.use(
      http.get('/api/stack-activity', () => ok({ schema_version: 1, active: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/latest', () => ok({ groups: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/color', () => ok({ targets: [], jobs: [] })),
      http.post('/api/db/:dbId/projects/:projectId/stack-previews/channels', () =>
        HttpResponse.json(
          { success: true, data: [{ ...job('gone', 100, 'preparing', []), preparing: '4 frames' }], error: null, status: 'ready' },
          { status: 202 }
        )
      ),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/:jobId', () =>
        HttpResponse.json({ success: false, data: null, error: 'Resource not found' }, { status: 404 })
      ),
    );
    render(<StackPreviewPanel dbId="test" projectId={1} images={images}
      selectionSource="visible" onOpenImage={() => undefined} />, { wrapper: wrapper() });
    await userEvent.click(await screen.findByRole('button', { name: 'Build stacks' }));
    expect(await screen.findByRole('button', { name: 'Preparing…' })).toBeInTheDocument();
    expect(await screen.findByRole('button', { name: 'Build stacks' }, { timeout: 4000 })).toBeEnabled();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByText('Resource not found')).toBeNull();
  });

  it('keeps other channels buildable and shows both queued builds', async () => {
    const jobs: Record<string, unknown> = {};
    server.use(
      http.get('/api/stack-activity', () => ok({ schema_version: 1, active: [] })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/latest', () => ok({
        schema_version: 1,
        database_id: 'test',
        project_id: 1,
        updated_unix_seconds: 0,
        groups: [],
      })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/color', () => ok({
        schema_version: 1,
        database_id: 'test',
        project_id: 1,
        targets: [],
        jobs: [],
      })),
      http.post(
        '/api/db/:dbId/projects/:projectId/stack-previews',
        async ({ request }) => {
          // A channel build names its channel; its images are the whole set.
          const body = (await request.json()) as { image_ids: number[]; channel?: { filter_name: string } };
          expect(body.image_ids).toEqual([1, 2, 3, 4]);
          if (body.channel?.filter_name === 'Ha') {
            const started = job('job-ha', 100, 'running', [group(0, 'Ha', 'running', [1, 2])]);
            jobs['job-ha'] = started;
            return ok(started);
          }
          const queued = job('job-oiii', 200, 'queued', [group(0, 'OIII', 'queued', [3, 4])]);
          jobs['job-oiii'] = queued;
          return ok(queued);
        }
      ),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/:jobId', ({ params }) =>
        ok(jobs[params.jobId as string])
      ),
    );

    render(
      <StackPreviewPanel
        dbId="test"
        projectId={1}
        images={images}
        selectionSource="visible"
        onOpenImage={() => undefined}
      />,
      { wrapper: wrapper() }
    );

    // Start the Ha channel; while it runs, OIII must stay buildable.
    const buildButtons = await screen.findAllByRole('button', { name: 'Build channel' });
    expect(buildButtons).toHaveLength(2);
    await userEvent.click(buildButtons[0]);
    await screen.findByText('1/2 frames');

    // The running channel's button is held, the other stays open.
    const afterStart = screen.getAllByRole('button', { name: 'Build channel' });
    const enabled = afterStart.filter((button) => !(button as HTMLButtonElement).disabled);
    expect(afterStart).toHaveLength(2);
    expect(enabled).toHaveLength(1);

    // Queue the second channel behind the first.
    await userEvent.click(enabled[0]);
    expect(await screen.findByText('2 builds in the queue')).toBeInTheDocument();
    expect((await screen.findAllByText('Waiting for stacker')).length).toBeGreaterThan(0);
    expect(screen.getByRole('button', { name: 'Stop all (2)' })).toBeEnabled();

    // The whole-set button never greyed out either.
    expect(screen.getByRole('button', { name: 'Build stacks' })).toBeEnabled();
  });

  it('labels a resumed build with its restored frames', async () => {
    const resumedGroup = {
      ...group(0, 'Ha', 'running', [1, 2]),
      processed_frames: 2,
      accepted_frames: 2,
      reused_frames: 2,
      eligible_frames: 3,
      total_candidates: 3,
    };
    server.use(
      http.get('/api/stack-activity', () => ok({
        schema_version: 1,
        active: [{
          kind: 'mono',
          job_id: 'job-resume',
          database_id: 'test',
          project_id: 1,
          state: 'running',
          label: 'Sh2 86 · Ha',
          detail: 'Registering frames',
          processed_units: 2,
          total_units: 3,
          created_unix_seconds: 100,
        }],
      })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/latest', () => ok({
        schema_version: 1,
        database_id: 'test',
        project_id: 1,
        updated_unix_seconds: 0,
        groups: [],
      })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/color', () => ok({
        schema_version: 1,
        database_id: 'test',
        project_id: 1,
        targets: [],
        jobs: [],
      })),
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/job-resume', () =>
        ok(job('job-resume', 100, 'running', [resumedGroup]))
      ),
    );

    render(
      <StackPreviewPanel
        dbId="test"
        projectId={1}
        images={images}
        selectionSource="visible"
        onOpenImage={() => undefined}
      />,
      { wrapper: wrapper() }
    );

    expect(await screen.findByText('2/3 frames · 2 resumed')).toBeInTheDocument();
  });
});
