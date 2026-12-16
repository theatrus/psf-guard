import { describe, expect, it } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import StackOscChannels from '../StackOscChannels';

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null, status: 'ready' });
}

function channel(targetId: number, filter: string, parent: string) {
  return {
    job_id: filter.padEnd(64, 'a'),
    artifact_revision: 'osc-1',
    accepted_only: false,
    created_unix_seconds: 1,
    osc: {
      parent_job_id: 'p'.padEnd(64, 'b'),
      parent_group_index: 0,
      parent_artifact_revision: 'r1',
      parent_filter_name: parent,
      role: filter.toLowerCase(),
      mode: 'ha_oiii',
      split_key: 'k',
    },
    group: {
      index: 0, target_id: targetId, target_name: 'NGC 2238', filter_name: filter, state: 'ready', phase: 'ready',
      frames: [], input_images: [],
    },
  };
}

function view(mode: string, channels: unknown[], split?: Record<string, unknown>) {
  return {
    filters: [
      { filter_name: 'L-eXtreme', mode, suggested_mode: 'ha_oiii', own_responses: false, ...(split ? { split } : {}) },
    ],
    channels,
  };
}

function split(state: 'queued' | 'running' | 'failed', more: Record<string, unknown> = {}) {
  return {
    job_id: 's'.padEnd(64, 'c'),
    database_id: 'test',
    project_id: 1,
    filter_name: 'L-eXtreme',
    state,
    stacks_done: 0,
    stacks_total: 1,
    ...more,
  };
}

const OSC = '/api/db/:dbId/projects/:projectId/stack-previews/osc';
const MODES = '/api/db/:dbId/projects/:projectId/stack-previews/osc/modes';

function renderCard(canChange = true, filterName = 'L-eXtreme') {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const Wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  return render(
    <StackOscChannels dbId="test" projectId={1} targetId={7} filterName={filterName} canChange={canChange} />,
    { wrapper: Wrapper }
  );
}

describe('StackOscChannels', () => {
  it('shows the mode of the filter and the channel stacks split from its stack', async () => {
    server.use(
      http.get(OSC, () =>
        ok(view('ha_oiii', [
          channel(7, 'Ha', 'L-eXtreme'),
          channel(7, 'OIII', 'L-eXtreme'),
          // Another target's channels are not this card's.
          channel(8, 'OIII', 'L-eXtreme'),
        ]))
      )
    );
    renderCard();
    const select = await screen.findByLabelText('Split into');
    expect(select).toHaveValue('ha_oiii');
    expect(
      screen.getByRole('option', { name: 'Dual narrowband (H-alpha and OIII) (suggested by the filter name)' })
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Channel stacks for color builds and PSF Studio: Ha, OIII\./)
    ).toBeInTheDocument();
  });

  it('saves another mode, shows the split job, then the channels the server split', async () => {
    let asked: unknown = null;
    let reads = 0;
    // What the server holds: the page reads it again while the split runs.
    let held = view('ha_oiii', []);
    server.use(
      http.get(OSC, () => {
        reads += 1;
        const answer = ok(held);
        // The split ends after the page has read its state once.
        if (held.filters[0].split) {
          held = view('rgb', [
            channel(7, 'R', 'L-eXtreme'),
            channel(7, 'G', 'L-eXtreme'),
            channel(7, 'B', 'L-eXtreme'),
          ]);
        }
        return answer;
      }),
      http.put(MODES, async ({ request }) => {
        asked = await request.json();
        held = view('rgb', [], split('running'));
        // The server answers at once: the mode is saved and the split is a job.
        return HttpResponse.json(
          { success: true, data: held, error: null, status: 'ready' },
          { status: 202 }
        );
      })
    );
    renderCard();
    const select = await screen.findByLabelText('Split into');
    expect(screen.getByText(/This stack has no channel stacks yet/)).toBeInTheDocument();
    await userEvent.selectOptions(select, 'rgb');
    await waitFor(() => expect(asked).toEqual({ filter_name: 'L-eXtreme', mode: 'rgb' }));
    // The saved mode and the job's state, before any channel exists.
    await waitFor(() => expect(select).toHaveValue('rgb'));
    expect(await screen.findByText(/Splitting the stack…/)).toBeInTheDocument();
    expect(
      await screen.findByText(/Channel stacks for color builds and PSF Studio: R, G, B\./, undefined, {
        timeout: 4000,
      })
    ).toBeInTheDocument();
    // Once no split is pending the card stops reading.
    const settled = reads;
    await new Promise((resolve) => setTimeout(resolve, 1300));
    expect(reads).toBe(settled);
  });

  it('shows the saved mode and the error when a split failed, and splits again on request', async () => {
    const asked: unknown[] = [];
    let reads = 0;
    let held = view('rgb', [], split('failed', {
      error: 'PSF Guard saved the mode but could not split a stack: NGC 2238 L-eXtreme: the file is missing',
    }));
    server.use(
      http.get(OSC, () => {
        reads += 1;
        return ok(held);
      }),
      http.put(MODES, async ({ request }) => {
        asked.push(await request.json());
        held = view('rgb', [], split('queued'));
        return ok(held);
      })
    );
    renderCard();
    // The server splits in the saved mode, so the card shows that mode.
    expect(await screen.findByLabelText('Split into')).toHaveValue('rgb');
    expect(screen.getByRole('alert')).toHaveTextContent(
      'PSF Guard saved the mode but could not split a stack: NGC 2238 L-eXtreme: the file is missing'
    );
    // A failed split is not pending: the card does not keep reading.
    await new Promise((resolve) => setTimeout(resolve, 1300));
    expect(reads).toBe(1);
    await userEvent.click(screen.getByRole('button', { name: 'Split the stack' }));
    await waitFor(() => expect(asked).toEqual([{ filter_name: 'L-eXtreme', mode: 'rgb' }]));
    expect(await screen.findByText(/The split starts when the split ahead of it ends\./)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Split the stack' })).not.toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('keeps the saved mode and shows the reason when the server refuses a mode', async () => {
    server.use(
      http.get(OSC, () => ok(view('ha_oiii', [channel(7, 'Ha', 'L-eXtreme')]))),
      http.put(MODES, () =>
        HttpResponse.json(
          {
            success: false,
            data: null,
            error: 'This project has no one-shot-color stack with the filter "L-eXtreme", so no mode was saved.',
            status: 'error',
          },
          { status: 400 }
        )
      )
    );
    renderCard();
    const select = await screen.findByLabelText('Split into');
    await userEvent.selectOptions(select, 'rgb');
    expect(await screen.findByRole('alert')).toHaveTextContent('so no mode was saved');
    expect(select).toHaveValue('ha_oiii');
  });

  it('reads again while a build splits the stack as its last step', async () => {
    let reads = 0;
    server.use(
      http.get(OSC, () => {
        reads += 1;
        return ok(
          reads === 1
            ? view('ha_oiii', [], split('running', { job_id: undefined, stacks_total: 0 }))
            : view('ha_oiii', [channel(7, 'Ha', 'L-eXtreme'), channel(7, 'OIII', 'L-eXtreme')])
        );
      })
    );
    renderCard();
    expect(await screen.findByText(/Splitting the stack…/)).toBeInTheDocument();
    expect(
      await screen.findByText(/Channel stacks for color builds and PSF Studio: Ha, OIII\./, undefined, {
        timeout: 4000,
      })
    ).toBeInTheDocument();
  });

  it('is disabled for an account that cannot change stacks, and absent for another filter', async () => {
    server.use(
      http.get(OSC, () => ok(view('ha_oiii', [])))
    );
    const first = renderCard(false);
    expect(await screen.findByLabelText('Split into')).toBeDisabled();
    first.unmount();
    const { container } = renderCard(true, 'OSC');
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });
});
