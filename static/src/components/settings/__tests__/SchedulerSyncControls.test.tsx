import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { HttpResponse, http } from 'msw';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import SchedulerSyncControls from '../SchedulerSyncControls';
import { discardCatalogSyncPreview } from '../../../utils/syncPreview';

const local = {
  id: 'local',
  name: 'Review copy',
  db_path: '/tmp/local.sqlite',
  image_dirs: ['/images/local'],
};
const telescope = {
  id: 'scope',
  name: 'Telescope scheduler',
  db_path: '/tmp/scope.sqlite',
  image_dirs: ['/images/scope'],
};

function wrapper() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
}

const counts = { inserted: 0, updated: 0, unchanged: 0, skipped: 0 };

describe('SchedulerSyncControls', () => {
  beforeEach(() => {
    sessionStorage.clear();
  });

  it('pins the opened catalog to the local side for every operation', async () => {
    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[telescope, local]} localDatabaseId="local" />, { wrapper: wrapper() });
    expect(screen.getByLabelText('Transfer destination')).toHaveValue('local');
    expect(screen.getByLabelText('Transfer destination')).toBeDisabled();
    expect(screen.getByLabelText('Transfer source')).toHaveValue('scope');
    expect(screen.queryByRole('button', { name: 'Swap source and destination' })).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    expect(screen.getByLabelText('Transfer source')).toHaveValue('local');
    expect(screen.getByLabelText('Transfer source')).toBeDisabled();
    expect(screen.getByLabelText('Transfer destination')).toHaveValue('scope');
    expect(screen.getByLabelText('Transfer destination')).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Send reviewed grades' }));
    expect(screen.getByLabelText('Transfer source')).toHaveValue('local');
  });

  it('leaves another catalog’s saved preview alone when opening or leaving this catalog', async () => {
    const reference = JSON.stringify({ localDbId: 'scope', previewId: 'foreign' });
    sessionStorage.setItem('psf-guard.scheduler-sync-preview', reference);
    sessionStorage.setItem('psf-guard.scheduler-sync-preview:scope', reference);
    const fetchPreview = vi.fn();
    server.use(http.get('/api/databases/scope/sync/previews/foreign', () => {
      fetchPreview();
      return HttpResponse.json({ success: false });
    }));
    render(<SchedulerSyncControls databases={[telescope, local]} localDatabaseId="local" />, { wrapper: wrapper() });
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(fetchPreview).not.toHaveBeenCalled();
    expect(screen.queryByRole('button', { name: 'Apply this preview' })).not.toBeInTheDocument();
    discardCatalogSyncPreview('local');
    expect(sessionStorage.getItem('psf-guard.scheduler-sync-preview:scope')).toBe(reference);
    expect(sessionStorage.getItem('psf-guard.scheduler-sync-preview')).toBe(reference);
  });

  it('defaults a TS connection to its own catalog when another catalog appears first', () => {
    render(<SchedulerSyncControls databases={[telescope, { ...local, ts_sync: { source_path: '/TS.sqlite', writeback: true, on_open: true, on_change: true, interval_minutes: 5 } }]} />, { wrapper: wrapper() });
    const selects = screen.getAllByRole('combobox');
    expect(selects[0]).toHaveValue('ts:local');
    expect(selects[1]).toHaveValue('local');
  });

  it('offers a saved TS file with a single owned catalog, including when it loads later', async () => {
    const requests: Record<string, unknown>[] = [];
    server.use(http.post('/api/databases/local/sync/preview', async ({ request }) => {
      requests.push(await request.json() as Record<string, unknown>);
      return HttpResponse.json({ success: false, error: 'preview recorded' }, { status: 400 });
    }));
    const { rerender } = render(<SchedulerSyncControls databases={[]} />, { wrapper: wrapper() });
    rerender(<SchedulerSyncControls databases={[{ ...local, ts_sync: { source_path: '/scope.sqlite', writeback: true, on_open: true, on_change: true, interval_minutes: 5 } }]} />);
    const user = userEvent.setup();
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText('Preview failed: preview recorded')).toBeInTheDocument();
    expect(requests[0]).toMatchObject({ peer_db_id: 'ts:local', kind: 'pull' });
    await user.click(screen.getByRole('button', { name: 'Send reviewed grades' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(requests[1]).toMatchObject({ peer_db_id: 'ts:local', kind: 'push_grades' });
  });

  it('restores a durable preview, then discards it if an endpoint disappears', async () => {
    const result = {
      kind: 'push_planning' as const,
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: counts,
      project: { ...counts, updated: 1 },
      ruleweight: counts,
      target: counts,
      exposureplan: counts,
      acquiredimage: null,
      imagedata: null,
      grades: null,
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 0,
      total_updated: 1,
    };
    sessionStorage.setItem(
      'psf-guard.scheduler-sync-preview',
      JSON.stringify({ localDbId: 'local', previewId: 'restored-preview' })
    );
    const discarded: string[] = [];
    server.use(
      http.delete('/api/databases/local/sync/previews/restored-preview', ({ request }) => {
        discarded.push(new URL(request.url).pathname);
        return HttpResponse.json({ success: true, data: true });
      }),
      http.get(
        '/api/databases/local/sync/previews/restored-preview',
        () => HttpResponse.json({
          success: true,
          data: {
            preview_id: 'restored-preview',
            created_at: 1,
            expires_at: 4_102_444_800,
            result,
          },
          error: null,
          status: 'ready',
        })
      )
    );

    const { rerender } = render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });

    expect(await screen.findByText('Restored the pending transfer preview.'))
      .toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Apply this preview' }))
      .toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Send planning' }))
      .toHaveAttribute('aria-pressed', 'true');
    rerender(<SchedulerSyncControls databases={[local]} />);
    await waitFor(() => expect(discarded).toEqual(['/api/databases/local/sync/previews/restored-preview']));
    expect(screen.queryByRole('button', { name: 'Apply this preview' })).not.toBeInTheDocument();
    expect(sessionStorage.getItem('psf-guard.scheduler-sync-preview')).toBeNull();
  });

  it('previews before applying a planning-only push', async () => {
    const requests: Array<Record<string, unknown>> = [];
    const result = {
      kind: 'push_planning',
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: counts,
      project: { ...counts, updated: 1 },
      ruleweight: counts,
      target: { ...counts, updated: 2 },
      exposureplan: { ...counts, inserted: 1 },
      acquiredimage: null,
      imagedata: null,
      grades: null,
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 1,
      total_updated: 3,
    };
    server.use(
      http.post('/api/databases/local/sync/preview', async ({ request }) => {
        const body = (await request.json()) as Record<string, unknown>;
        requests.push(body);
        return HttpResponse.json({
          success: true,
          data: {
            preview_id: 'planning-preview',
            created_at: 1,
            expires_at: 4_102_444_800,
            result,
          },
          error: null,
          status: 'ready',
        });
      }),
      http.post(
        '/api/databases/local/sync/previews/planning-preview/apply',
        () => {
          requests.push({ preview_id: 'planning-preview' });
          return HttpResponse.json({
            success: true,
            data: { ...result, dry_run: false },
            error: null,
            status: 'ready',
          });
        }
      )
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });

    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText(/1 rows will be added and 3 updated/)).toBeInTheDocument();
    expect(requests).toHaveLength(1);
    expect(requests[0]).toMatchObject({
      peer_db_id: 'scope',
      kind: 'push_planning',
      dry_run: true,
    });

    await user.click(screen.getByRole('button', { name: 'Apply this preview' }));
    expect(await screen.findByText(/Send planning complete/)).toBeInTheDocument();
    expect(requests).toHaveLength(2);
    expect(requests[1]).toEqual({ preview_id: 'planning-preview' });
  });

  it('says which projects a transfer deletes because the source catalog deleted them', async () => {
    const result = {
      kind: 'push_planning',
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: counts,
      project: { ...counts, deleted: 1 },
      ruleweight: counts,
      target: { ...counts, deleted: 2 },
      exposureplan: { ...counts, deleted: 1 },
      acquiredimage: null,
      imagedata: null,
      grades: null,
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 0,
      total_updated: 0,
    };
    server.use(
      http.post('/api/databases/local/sync/preview', () => HttpResponse.json({
        success: true,
        data: { preview_id: 'deleting-preview', created_at: 1, expires_at: 4_102_444_800, result },
        error: null,
        status: 'ready',
      })),
      http.post('/api/databases/local/sync/previews/deleting-preview/apply', () => HttpResponse.json({
        success: true,
        data: { ...result, dry_run: false },
        error: null,
        status: 'ready',
      })),
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, { wrapper: wrapper() });
    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText(
      'Deletes 1 project that the source database deleted, with 2 targets and 1 exposure plan. Nothing was captured for it in the destination.',
    )).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Apply this preview' }));
    expect(await screen.findByText('Send planning complete: 0 added, 0 updated, 1 project deleted.')).toBeInTheDocument();
  });

  it('says when a transfer merges the destination’s repeated exposure templates', async () => {
    const result = {
      kind: 'push_planning',
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: { ...counts, deleted: 3 },
      project: counts,
      ruleweight: counts,
      target: counts,
      exposureplan: counts,
      acquiredimage: null,
      imagedata: null,
      grades: null,
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 0,
      total_updated: 0,
    };
    server.use(
      http.post('/api/databases/local/sync/preview', () => HttpResponse.json({
        success: true,
        data: { preview_id: 'merging-preview', created_at: 1, expires_at: 4_102_444_800, result },
        error: null,
        status: 'ready',
      })),
      http.post('/api/databases/local/sync/previews/merging-preview/apply', () => HttpResponse.json({
        success: true,
        data: { ...result, dry_run: false },
        error: null,
        status: 'ready',
      })),
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, { wrapper: wrapper() });
    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText(
      'Merges 3 repeated exposure templates in the destination. Their plans move to the identical template that stays.',
    )).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Apply this preview' }));
    expect(await screen.findByText('Send planning complete: 0 added, 0 updated, 3 repeated exposure templates merged.')).toBeInTheDocument();
  });

  it('stops a preview whose inputs changed and ignores its late reply', async () => {
    let answer: (() => void) | undefined;
    const stops: string[] = [];
    server.use(
      http.post('/api/databases/local/sync/preview', async () => {
        await new Promise<void>(resolve => {
          answer = resolve;
        });
        return HttpResponse.json(
          { success: false, error: 'A newer preview of this sync replaced this one.' },
          { status: 409 }
        );
      }),
      http.post('/api/previews/sync/local/stop', ({ request }) => {
        stops.push(new URL(request.url).pathname);
        return HttpResponse.json({ success: true, data: true, error: null, status: 'ready' });
      })
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });
    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText('Checking databases…')).toBeInTheDocument();
    // The form stays live while the preview runs.
    const grades = screen.getByRole('button', { name: 'Send reviewed grades' });
    expect(grades).toBeEnabled();
    await user.click(grades);
    await vi.waitFor(() => expect(stops).toEqual(['/api/previews/sync/local/stop']));
    expect(screen.queryByText('Checking databases…')).not.toBeInTheDocument();

    // The stopped request's conflict is not shown.
    answer?.();
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(screen.queryByText(/Preview failed/)).not.toBeInTheDocument();
  });

  it('sends the next preview only once the stop of the last one is answered', async () => {
    const order: string[] = [];
    let answerStop: (() => void) | undefined;
    let previews = 0;
    server.use(
      http.post('/api/databases/local/sync/preview', async () => {
        previews += 1;
        order.push(`preview ${previews}`);
        if (previews === 1) await new Promise(() => undefined);
        return HttpResponse.json({ success: false, error: 'recorded' }, { status: 400 });
      }),
      http.post('/api/previews/sync/local/stop', async () => {
        await new Promise<void>(resolve => {
          answerStop = resolve;
        });
        order.push('stop');
        return HttpResponse.json({ success: true, data: true, error: null, status: 'ready' });
      })
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, { wrapper: wrapper() });
    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    await vi.waitFor(() => expect(order).toEqual(['preview 1']));
    await user.click(screen.getByRole('button', { name: 'Send reviewed grades' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    await new Promise(resolve => setTimeout(resolve, 20));
    // The new preview waits for the stop.
    expect(order).toEqual(['preview 1']);
    answerStop?.();
    await vi.waitFor(() => expect(order).toEqual(['preview 1', 'stop', 'preview 2']));
  });

  it('offers a full pull with image data by default', async () => {
    let body: Record<string, unknown> | null = null;
    server.use(
      http.post('/api/databases/scope/sync/preview', async ({ request }) => {
        body = (await request.json()) as Record<string, unknown>;
        return HttpResponse.json({
          success: true,
          data: {
            preview_id: 'merge-preview',
            created_at: 1,
            expires_at: 4_102_444_800,
            result: {
              kind: 'pull',
              dry_run: true,
              source_db_id: 'local',
              destination_db_id: 'scope',
              exposuretemplate: counts,
              project: counts,
              ruleweight: counts,
              target: counts,
              exposureplan: counts,
              acquiredimage: { ...counts, inserted: 5 },
              imagedata: { ...counts, inserted: 5 },
              grades: null,
              grade_filled: 0,
              grade_preserved: 0,
              imagedata_bytes: 500,
              total_inserted: 10,
              total_updated: 0,
              calibration: {
                frames: counts,
                grades: { ...counts, updated: 2 },
                kept_out: 1,
                used_anyway: 1,
                cleared: 0,
              },
            },
          },
          error: null,
          status: 'ready',
        });
      })
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    expect(await screen.findByText(/10 rows will be added/)).toBeInTheDocument();
    // A Keep out or Use anyway from the source changes the destination's
    // masters at Apply, so the preview says so.
    expect(
      screen.getByText(
        'Calibration choices: 1 kept out, 1 used anyway. Masters built from these frames change.'
      )
    ).toBeInTheDocument();
    expect(body).toMatchObject({
      peer_db_id: 'local',
      kind: 'pull',
      dry_run: true,
      with_image_data: true,
    });

    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    expect(
      screen.queryByRole('button', { name: 'Apply this preview' })
    ).not.toBeInTheDocument();
  });

  it('previews reviewed grades before offering a grade push', async () => {
    const requests: Array<Record<string, unknown>> = [];
    const result = {
      kind: 'push_grades',
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: counts,
      project: counts,
      ruleweight: counts,
      target: counts,
      exposureplan: counts,
      acquiredimage: null,
      imagedata: null,
      grades: {
        source_considered: 8,
        source_no_guid: 0,
        matched: 7,
        changed: 3,
        unchanged: 4,
        unmatched_source: 1,
        destination_only: 2,
        duplicate_guids: 0,
        transitions: { 'Pending→Accepted': 2, 'Pending→Rejected': 1 },
      },
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 0,
      total_updated: 3,
    };
    server.use(
      http.post('/api/databases/local/sync/preview', async ({ request }) => {
        const body = (await request.json()) as Record<string, unknown>;
        requests.push(body);
        return HttpResponse.json({
          success: true,
          data: {
            preview_id: 'grade-preview',
            created_at: 1,
            expires_at: 4_102_444_800,
            result,
          },
          error: null,
          status: 'ready',
        });
      }),
      http.post('/api/databases/local/sync/previews/grade-preview/apply', () => {
        requests.push({ preview_id: 'grade-preview' });
        return HttpResponse.json({
          success: true,
          data: { ...result, dry_run: false },
          error: null,
          status: 'ready',
        });
      })
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });

    await user.click(screen.getByRole('button', { name: 'Send reviewed grades' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));

    expect(
      await screen.findByText('3 reviewed grade(s) will change')
    ).toBeInTheDocument();
    expect(screen.getByText('Pending→Accepted: 2')).toBeInTheDocument();
    expect(requests[0]).toMatchObject({
      peer_db_id: 'scope',
      kind: 'push_grades',
      dry_run: true,
      reviewed_only: true,
    });

    await user.click(screen.getByRole('button', { name: 'Apply this preview' }));
    expect(await screen.findByText(/Send reviewed grades complete/))
      .toBeInTheDocument();
    expect(requests[1]).toMatchObject({
      preview_id: 'grade-preview',
    });
  });

  it('keeps the preview when apply refuses a changed destination', async () => {
    const result = {
      kind: 'push_planning',
      dry_run: true,
      source_db_id: 'local',
      destination_db_id: 'scope',
      exposuretemplate: counts,
      project: { ...counts, updated: 1 },
      ruleweight: counts,
      target: counts,
      exposureplan: counts,
      acquiredimage: null,
      imagedata: null,
      grades: null,
      grade_filled: 0,
      grade_preserved: 0,
      imagedata_bytes: 0,
      total_inserted: 0,
      total_updated: 1,
    };
    server.use(
      http.post('/api/databases/local/sync/preview', () =>
        HttpResponse.json({
          success: true,
          data: {
            preview_id: 'stale-preview',
            created_at: 1,
            expires_at: 4_102_444_800,
            result,
          },
          error: null,
          status: 'ready',
        })
      ),
      http.post(
        '/api/databases/local/sync/previews/stale-preview/apply',
        () =>
          HttpResponse.json(
            {
              success: false,
              data: null,
              error:
                'This preview is stale because a source or destination database changed. Preview again.',
              status: null,
            },
            { status: 409 }
          )
      )
    );

    const user = userEvent.setup();
    render(<SchedulerSyncControls databases={[local, telescope]} />, {
      wrapper: wrapper(),
    });

    await user.click(screen.getByRole('button', { name: 'Send planning' }));
    await user.click(screen.getByRole('button', { name: 'Preview changes' }));
    await user.click(
      await screen.findByRole('button', { name: 'Apply this preview' })
    );

    expect(await screen.findByText(/Apply failed: This preview is stale/))
      .toBeInTheDocument();
    // The apply wrote nothing, so the reviewed preview survives the refusal
    // rather than making the user rebuild it to try again.
    expect(
      screen.getByRole('button', { name: 'Apply this preview' })
    ).toBeInTheDocument();
  });
});
