import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import type { TargetPositionPreview, TargetPositionsReport, TargetPositionsStatus } from '../../../api/types';
import TargetPositionsRepair from '../TargetPositionsRepair';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });

function mount(canManage = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  return render(<TargetPositionsRepair dbId="rig" dbName="Rig" canManage={canManage} />, { wrapper });
}

function misplaced(target_id: number, target_name: string, move_arcsec: number): TargetPositionPreview {
  return {
    target_id, target_name, status: 'ready', stored: { ra_deg: 10, dec_deg: 20 }, frames: 12, solved: 10, agreeing: 9,
    measured: { ra_deg: 10.5, dec_deg: 20.2 }, spread_arcsec: 30, short_side_arcsec: 900, move_arcsec,
    off_target_rejects: target_id === 7 ? 3 : 0, off_target_kept: 0,
  };
}

const REPORT: TargetPositionsReport = {
  targets: 5,
  misplaced: [misplaced(7, 'Faint Nebula', 2700), misplaced(8, 'Open Cluster', 600)],
  in_place: 2,
  no_solves: 1,
  frames_disagree: 0,
};

const IDLE: TargetPositionsStatus = {
  state: 'idle', title: 'Checking target positions', label: '', percent: null, action: null, done: 0, total: 0, run: 0,
  started_at: null, finished_at: null, report: null, checked_at: null, moved: null, error: null,
};

/** The catalog's job, mocked: a run finishes as it starts. */
function mockJob() {
  const moves: unknown[] = [];
  let status = IDLE;
  const finish = (change: Partial<TargetPositionsStatus>) => {
    const run = status.run + 1;
    status = { ...status, ...change, run, state: 'done', finished_at: run };
    return HttpResponse.json({ success: true, data: status, error: null }, { status: 202 });
  };
  server.use(
    http.get('/api/db/rig/target-positions', () => ok(status)),
    http.post('/api/db/rig/target-positions/check', () => finish({ action: 'check', report: REPORT, checked_at: 1 })),
    http.post('/api/db/rig/target-positions/move', async ({ request }) => {
      moves.push(await request.json());
      return finish({
        action: 'move',
        title: 'Moving targets',
        report: { ...REPORT, misplaced: [REPORT.misplaced[1]] },
        moved: { run: status.run + 1, finished_at: 2, moved: 1, returned_to_pending: 3, changed: ['Open Cluster'] },
      });
    }),
  );
  return moves;
}

describe('Target positions', () => {
  it('lists the misplaced targets a check finds and moves them with the positions it showed', async () => {
    const moves = mockJob();
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'Check target positions' }));
    const list = await screen.findByTestId('misplaced-targets');
    expect(within(list).getAllByRole('listitem')).toHaveLength(2);
    expect(list).toHaveTextContent('Faint Nebula: 45.0′ away; 9 of 10 solved frames agree; 3 off-target rejects return to Pending');
    expect(screen.getByText(/2 targets are where their frames point/)).toBeInTheDocument();
    expect(screen.getByText(/1 target has no frame with a plate solve/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Move 2 targets' }));
    await waitFor(() => expect(moves).toHaveLength(1));
    expect(moves[0]).toEqual({ targets: [
      { target_id: 7, from: { ra_deg: 10, dec_deg: 20 }, to: { ra_deg: 10.5, dec_deg: 20.2 } },
      { target_id: 8, from: { ra_deg: 10, dec_deg: 20 }, to: { ra_deg: 10.5, dec_deg: 20.2 } },
    ] });
    expect(await screen.findByText(/Moved 1 target\. 3 frames rejected as off target are Pending again\. 1 target changed since the check and stayed where it is: Open Cluster\. Check again to review it\./))
      .toBeInTheDocument();
  });

  it('says so when every target is where its frames point', async () => {
    mockJob();
    server.use(http.post('/api/db/rig/target-positions/check', () =>
      HttpResponse.json({ success: true, data: { ...IDLE, state: 'done', action: 'check', run: 1, finished_at: 1, report: { ...REPORT, misplaced: [] } }, error: null }, { status: 202 })));
    mount();
    fireEvent.click(await screen.findByRole('button', { name: 'Check target positions' }));
    expect(await screen.findByText(/No checked target is stored away from where its frames point/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Move/ })).not.toBeInTheDocument();
  });

  it('shows nothing to an account that cannot edit', () => {
    mockJob();
    const { container } = mount(false);
    expect(container).toBeEmptyDOMElement();
  });
});
