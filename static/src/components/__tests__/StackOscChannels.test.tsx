import { describe, expect, it } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../test/msw-server';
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

function view(mode: string, channels: unknown[]) {
  return {
    filters: [{ filter_name: 'L-eXtreme', mode, suggested_mode: 'ha_oiii', own_responses: false }],
    channels,
  };
}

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
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/osc', () =>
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

  it('saves another mode and shows the channels the server split', async () => {
    let asked: unknown = null;
    // What the server holds: the page reads it again after the change.
    let held = view('ha_oiii', []);
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/osc', () => ok(held)),
      http.put('/api/db/:dbId/projects/:projectId/stack-previews/osc/modes', async ({ request }) => {
        asked = await request.json();
        held = view('rgb', [
          channel(7, 'R', 'L-eXtreme'),
          channel(7, 'G', 'L-eXtreme'),
          channel(7, 'B', 'L-eXtreme'),
        ]);
        return ok(held);
      })
    );
    renderCard();
    const select = await screen.findByLabelText('Split into');
    expect(
      screen.getByText(/The channel stacks are made when the stack is next built/)
    ).toBeInTheDocument();
    await userEvent.selectOptions(select, 'rgb');
    await waitFor(() => expect(asked).toEqual({ filter_name: 'L-eXtreme', mode: 'rgb' }));
    await waitFor(() => expect(select).toHaveValue('rgb'));
    expect(
      screen.getByText(/Channel stacks for color builds and PSF Studio: R, G, B\./)
    ).toBeInTheDocument();
  });

  it('is disabled for an account that cannot change stacks, and absent for another filter', async () => {
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/stack-previews/osc', () => ok(view('ha_oiii', [])))
    );
    const first = renderCard(false);
    expect(await screen.findByLabelText('Split into')).toBeDisabled();
    first.unmount();
    const { container } = renderCard(true, 'OSC');
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });
});
