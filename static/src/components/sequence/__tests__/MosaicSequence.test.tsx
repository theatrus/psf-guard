import { describe, expect, it, onTestFinished } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, useLocation } from 'react-router-dom';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import SequenceView from '../SequenceView';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null, status: 'ready' });

const image = (id: number, targetId: number, acquired: number, filter = 'L') => ({
  id,
  project_id: 1,
  project_name: 'Heart',
  project_display_name: 'Heart',
  target_id: targetId,
  target_name: `Heart ${targetId}`,
  acquired_date: acquired,
  filter_name: filter,
  grading_status: 0,
  reject_reason: null,
  metadata: { FileName: `${id}.fits` },
  filesystem_path: `/images/${id}.fits`,
});

function Location() {
  const location = useLocation();
  return <output data-testid="location">{location.pathname}{location.search}</output>;
}

/** The requests the view has made: which have finished, and whether any is
 *  still under way. Stops recording when the test ends. */
function recordRequests() {
  const finished: string[] = [];
  let pending = 0;
  const start = () => { pending += 1; };
  const end = ({ request }: { request: Request }) => {
    pending -= 1;
    finished.push(new URL(request.url).pathname + new URL(request.url).search);
  };
  server.events.on('request:start', start);
  server.events.on('request:end', end);
  onTestFinished(() => {
    server.events.removeListener('request:start', start);
    server.events.removeListener('request:end', end);
  });
  return { finished, idle: () => pending === 0 };
}

function mount(route: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const Wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[route]}>{children}<Location /></MemoryRouter>
    </QueryClientProvider>
  );
  return render(<SequenceView />, { wrapper: Wrapper });
}

describe("a mosaic's sequence", () => {
  it('interleaves every panel by capture time, names each frame by its panel, and opens a panel', async () => {
    server.use(
      http.get('/api/db/test/query/fields', () => ok([])),
      http.post('/api/db/:dbId/images/query/ids', async ({ request }) => {
        expect(await request.json()).toMatchObject({ scope: "filter in ('R')" });
        return ok([4]);
      }),
      http.get('/api/db/:dbId/images', () => ok([
        image(1, 20, 400), image(2, 21, 100), image(3, 20, 200), image(4, 21, 300, 'R'),
      ])),
      http.get('/api/db/test/projects/1/mosaic', () => ok({ mosaic: {
        project_id: 1, name: 'Heart', source: 'inferred', rows: 1, columns: 2,
        panels: [
          { target_id: 20, target_name: 'Heart 20', panel_id: 'r1c1', row: 1, column: 1 },
          { target_id: 21, target_name: 'Heart 21', panel_id: 'r1c2', row: 1, column: 2 },
        ],
      } })),
    );
    const requests = recordRequests();
    mount('/sequence?db=test&project=1&mosaic=1');

    const frames = await screen.findByRole('list', { name: 'Frames in capture order' });
    expect(screen.getByRole('heading', { name: 'Heart mosaic (2 panels)' })).toBeInTheDocument();
    const items = within(frames).getAllByRole('listitem');
    expect(items.map(item => item.getAttribute('data-image-id'))).toEqual(['2', '3', '4', '1']);
    expect(items.map(item => item.querySelector('.mosaic-sequence-panel')?.textContent)).toEqual(['r1c2', 'r1c1', 'r1c2', 'r1c1']);
    // It stays on the mosaic rather than narrowing to the first frame's target.
    expect(screen.getByTestId('location')).toHaveTextContent('mosaic=1');

    fireEvent.change(screen.getByLabelText('Filter:'), { target: { value: 'R' } });
    await waitFor(() => expect(within(frames).getAllByRole('listitem')).toHaveLength(1));
    const toggle = screen.getByRole('button', { name: 'Advanced query' });
    expect(screen.queryByRole('region', { name: 'Frame query' })).toBeNull();
    fireEvent.click(toggle);
    expect(screen.getByLabelText('Scope')).toHaveValue("filter in ('R')");
    expect(screen.getByText('1 match')).toBeInTheDocument();
    fireEvent.click(toggle);
    expect(screen.queryByText('1 match')).toBeNull();
    expect(within(frames).getAllByRole('listitem')).toHaveLength(1);

    fireEvent.click(within(screen.getByRole('group', { name: "Open a panel's sequence" })).getByRole('button', { name: /r1c2/ }));
    expect(screen.getByTestId('location')).toHaveTextContent('target=21');
    expect(screen.getByTestId('location')).not.toHaveTextContent('mosaic=1');
    // The panel's view loads its own frames and analysis. Wait for those
    // requests: a response that arrives after the test file ends can log
    // while Vitest closes the worker, which fails the run with "Closing rpc
    // while onUserConsoleLog was pending".
    // A finished request can start another on the next tick, so the view
    // counts as quiet only when it stays idle across one.
    await waitFor(async () => {
      expect(requests.finished.some((url) => url.startsWith('/api/db/test/analysis/sequence?target_id=21'))).toBe(true);
      expect(requests.idle()).toBe(true);
      await act(async () => {});
      expect(requests.idle()).toBe(true);
    });
  });

  it('calls each panel by the name its target gives it', async () => {
    server.use(
      http.get('/api/db/:dbId/images', () => ok([image(1, 20, 400), image(2, 21, 100)])),
      http.get('/api/db/test/projects/1/mosaic', () => ok({ mosaic: {
        project_id: 1, name: 'Lantern', source: 'director', rows: 1, columns: 2,
        panels: [
          { target_id: 20, target_name: 'Lantern Core', panel_id: 'r1c1', panel_name: 'Core', row: 1, column: 1 },
          { target_id: 21, target_name: 'Lantern p2', panel_id: 'p2', row: 1, column: 2 },
        ],
      } })),
    );
    const requests = recordRequests();
    mount('/sequence?db=test&project=1&mosaic=1');
    const frames = await screen.findByRole('list', { name: 'Frames in capture order' });
    expect(within(frames).getAllByRole('listitem').map(item => item.querySelector('.mosaic-sequence-panel')?.textContent)).toEqual(['p2', 'Core']);
    const open = within(screen.getByRole('group', { name: "Open a panel's sequence" })).getAllByRole('button');
    expect(open.map(button => button.querySelector('.target-card-name')?.textContent)).toEqual(['Core', 'p2']);
    await waitFor(async () => {
      expect(requests.idle()).toBe(true);
      await act(async () => {});
      expect(requests.idle()).toBe(true);
    });
  });
});
