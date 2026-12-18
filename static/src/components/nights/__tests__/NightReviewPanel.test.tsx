import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render, screen, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import type { NightReview } from '../../../api/types';
import NightReviewPanel from '../NightReviewPanel';
import { night, rig } from './fixtures';
import { formatClock } from '../nightsModel';

const RIG = rig({ time_zone: 'UTC' });
const NIGHT = night(0);
const ROW = { project_id: 7, project_name: 'Sample', target_id: 70, target_name: 'Sample target', planned_frames: 0, planned_seconds: 0, captured: 0, accepted: 0, rejected: 0, pending: 0, captured_seconds: 0 };

function review(overrides: Partial<NightReview> = {}): NightReview {
  return {
    date: NIGHT.date,
    span: { start_ms: NIGHT.noon_ms, end_ms: NIGHT.noon_ms + 86_400_000 },
    runtime: 'target_scheduler',
    forecast: { date: NIGHT.date, saved_at_ms: NIGHT.noon_ms, runtime: 'target_scheduler', timing: { download_seconds: 15, dither_seconds: 15, target_change_seconds: 90, filter_change_seconds: 10, autofocus_seconds: 120, autofocus_every_minutes: 0 }, rows: [] },
    rows: [
      { ...ROW, filter: 'Ha', planned_frames: 24, planned_seconds: 7200, captured: 20, accepted: 15, rejected: 3, pending: 2, captured_seconds: 6000 },
      { ...ROW, filter: 'OIII', planned_frames: 12, planned_seconds: 3600 },
      { ...ROW, filter: 'SII', captured: 2, accepted: 2, captured_seconds: 600 },
    ],
    totals: { planned_frames: 36, planned_seconds: 10800, captured: 22, accepted: 17, rejected: 3, pending: 2, captured_seconds: 6600 },
    between: { count: 20, total_seconds: 610, median_seconds: 28, longest_seconds: 95, unexplained_seconds: null, frames_without_start: 1 },
    steps: null,
    pauses: [{ start_ms: Date.UTC(2026, 8, 25, 7, 0), end_ms: Date.UTC(2026, 8, 25, 7, 45) }],
    warnings: [],
    ...overrides,
  };
}

function mount(answer: NightReview) {
  server.use(http.get(`/api/director/v1/rigs/${RIG.rig.id}/night-review/${NIGHT.date}`, () => HttpResponse.json({ success: true, data: answer })));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}><NightReviewPanel rig={RIG} night={NIGHT} /></QueryClientProvider>);
}

describe('Night review', () => {
  it('lists each filter planned beside captured, marks what was missed or not planned, and leaves gaps unexplained', async () => {
    mount(review());
    const table = await screen.findByRole('table', { name: 'Planned and captured by target and filter' });
    const rows = within(table).getAllByRole('row');
    expect(rows[1]).toHaveTextContent('SampleSample targetHa24 · 2.0 h20 · 1.7 h1532');
    expect(within(rows[2]).getByText('missed')).toBeInTheDocument();
    expect(rows[2]).toHaveClass('is-idle-plan');
    expect(within(rows[3]).getByText('not planned')).toBeInTheDocument();
    expect(rows[4]).toHaveTextContent('All36 · 3.0 h22 · 1.8 h1732');
    expect(screen.getByText('20 gaps between exposures, 10 min 10 s in all; median 28 s, longest 1 min 35 s.')).toBeInTheDocument();
    expect(screen.getByText('Only Director rigs report how long each step takes, so this time is not broken down.')).toBeInTheDocument();
    expect(screen.getByText('1 frame has no recorded start time or length and is left out of these times.')).toBeInTheDocument();
    const [from, to] = [Date.UTC(2026, 8, 25, 7, 0), Date.UTC(2026, 8, 25, 7, 45)].map(ms => formatClock(ms, 'UTC'));
    expect(screen.getByText(`Breaks of 15 minutes or more, with no recorded cause: ${from} – ${to}.`)).toBeInTheDocument();
  });

  it("lists only what was captured when no forecast was saved, and a Director rig's steps", async () => {
    mount(review({
      forecast: null,
      runtime: 'director',
      rows: [{ ...ROW, filter: 'Ha', captured: 3, accepted: 3, captured_seconds: 900 }],
      steps: [
        { step: 'filter_change', count: 2, total_seconds: 8, median_seconds: 4 },
        { step: 'dither', count: 10, total_seconds: 150, median_seconds: 14 },
      ],
      between: { count: 12, total_seconds: 400, median_seconds: 30, longest_seconds: 60, unexplained_seconds: 242, frames_without_start: 0 },
      pauses: [],
    }));
    expect(await screen.findByText(/No forecast was saved before this night began/)).toBeInTheDocument();
    const table = screen.getByRole('table', { name: 'Planned and captured by target and filter' });
    expect(within(table).queryByRole('columnheader', { name: 'Planned' })).toBeNull();
    const steps = screen.getByRole('list', { name: 'Reported steps' });
    expect(within(steps).getAllByRole('listitem').map(item => item.textContent)).toEqual([
      'Filter change: 2 times, 8 s in all, median 4 s',
      'Dither: 10 times, 2 min 30 s in all, median 14 s',
      'Not explained by any reported step: 4 min 2 s',
    ]);
  });
});
