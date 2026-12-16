import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import AlertSettings from '../AlertSettings';
import type { AlertSettings as Settings, AlertSettingsResponse } from '../../../api/alertTypes';

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const off: Settings = {
  destinations: [],
  frames_turning_bad: { on: false, frames: 3 },
  goal_reached: { on: false },
  stacks_refreshed: { on: false, send: 'each_target' },
  tonights_plan: { on: false, minutes_before_dusk: 60 },
  server_address: null,
};

const ok = <T,>(data: T) => ({ success: true, data, error: null });
const loaded = (settings: Settings, can_save = true, paired: string[] = []): AlertSettingsResponse => ({
  settings,
  can_save,
  min_bad_frames: 2,
  max_bad_frames: 20,
  max_minutes_before_dusk: 360,
  paired,
});

describe('AlertSettings', () => {
  it('turns an alert on, adds an ntfy destination and saves', async () => {
    let saved: Settings | null = null;
    server.use(
      http.get('/api/settings/alerts', () => HttpResponse.json(ok(loaded(off)))),
      http.put('/api/settings/alerts', async ({ request }) => {
        saved = (await request.json()) as Settings;
        return HttpResponse.json(ok(loaded(saved)));
      })
    );
    render(<AlertSettings />, { wrapper: wrapper() });

    expect(
      await screen.findByText('Turn on an alert and add a destination to receive messages.')
    ).toBeInTheDocument();
    const save = screen.getByRole('button', { name: 'Save' });
    expect(save).toBeDisabled();

    fireEvent.click(screen.getByRole('checkbox', { name: /Frames turning bad/ }));
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Bad frames in a row' }), {
      target: { value: '4' },
    });
    const stacksMessages = screen.getByRole('combobox', { name: 'Stacks messages' });
    expect(stacksMessages).toBeDisabled();
    fireEvent.click(screen.getByRole('checkbox', { name: /Stacks refreshed/ }));
    fireEvent.change(stacksMessages, { target: { value: 'summary' } });
    const beforeDusk = screen.getByRole('spinbutton', { name: 'Minutes before dusk' });
    expect(beforeDusk).toBeDisabled();
    fireEvent.click(screen.getByRole('checkbox', { name: /Tonight’s plan/ }));
    fireEvent.change(beforeDusk, { target: { value: '90' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add destination' }));
    const destination = screen.getByRole('region', { name: 'ntfy destination' });
    fireEvent.change(within(destination).getByRole('textbox', { name: 'Name' }), {
      target: { value: 'Phone' },
    });
    fireEvent.change(within(destination).getByRole('textbox', { name: /Address/ }), {
      target: { value: 'https://ntfy.sh/my-observatory' },
    });
    fireEvent.change(screen.getByRole('textbox', { name: /Server address/ }), {
      target: { value: 'https://guard.example.net' },
    });
    fireEvent.click(save);

    await waitFor(() => expect(saved).not.toBeNull());
    expect(saved!.frames_turning_bad).toEqual({ on: true, frames: 4 });
    expect(saved!.goal_reached).toEqual({ on: false });
    expect(saved!.stacks_refreshed).toEqual({ on: true, send: 'summary' });
    expect(saved!.tonights_plan).toEqual({ on: true, minutes_before_dusk: 90 });
    expect(saved!.server_address).toBe('https://guard.example.net');
    expect(saved!.destinations).toEqual([
      expect.objectContaining({
        name: 'Phone',
        kind: 'ntfy',
        url: 'https://ntfy.sh/my-observatory',
        on: true,
      }),
    ]);
    await waitFor(() => expect(save).toBeDisabled());
  });

  it('sends a test message and shows whether the destination accepted it', async () => {
    const settings: Settings = {
      ...off,
      goal_reached: { on: true },
      destinations: [
        { id: 'd1', name: 'Team', kind: 'discord', url: 'https://discord.com/api/webhooks/1/x', on: true },
      ],
    };
    let tested: unknown = null;
    server.use(
      http.get('/api/settings/alerts', () => HttpResponse.json(ok(loaded(settings)))),
      http.post('/api/settings/alerts/test', async ({ request }) => {
        tested = await request.json();
        return HttpResponse.json(
          ok({ destination: 'Team', sent: false, status: 404, error: 'Discord answered 404 Not Found' })
        );
      })
    );
    render(<AlertSettings />, { wrapper: wrapper() });

    const destination = await screen.findByRole('region', { name: 'Team destination' });
    // Discord's webhook address is its secret: it takes no token.
    expect(within(destination).queryByLabelText(/Access token/)).not.toBeInTheDocument();
    fireEvent.click(within(destination).getByRole('button', { name: 'Send test' }));
    expect(
      await within(destination).findByText('Not sent: Discord answered 404 Not Found.')
    ).toBeInTheDocument();
    expect(tested).toEqual({ destination: settings.destinations[0], server_address: null });
  });

  it('pairs a saved Chatstronomy destination with a code from the Hub', async () => {
    const hub: Settings = {
      ...off,
      frames_turning_bad: { on: true, frames: 3 },
      destinations: [
        { id: 'h1', name: 'Observatory Discord', kind: 'chatstronomy', url: 'https://hub.chatstronomy.com', on: true },
      ],
    };
    let paired: unknown = null;
    server.use(
      http.get('/api/settings/alerts', () => HttpResponse.json(ok(loaded(hub)))),
      http.post('/api/settings/alerts/pair', async ({ request }) => {
        paired = await request.json();
        return HttpResponse.json(ok(loaded(hub, true, ['h1'])));
      })
    );
    render(<AlertSettings />, { wrapper: wrapper() });

    const destination = await screen.findByRole('region', { name: 'Observatory Discord destination' });
    expect(within(destination).getByText('Not paired.')).toBeInTheDocument();
    // The Hub posts with its pairing, so a test waits for one, and the Hub
    // takes no access token.
    expect(within(destination).getByRole('button', { name: 'Send test' })).toBeDisabled();
    expect(within(destination).queryByLabelText(/Access token/)).not.toBeInTheDocument();
    const pairButton = within(destination).getByRole('button', { name: 'Pair' });
    expect(pairButton).toBeDisabled();
    fireEvent.change(within(destination).getByRole('textbox', { name: /Pairing code/ }), {
      target: { value: ' csdp_abc ' },
    });
    fireEvent.click(pairButton);

    expect(await within(destination).findByText('Paired with the Hub.')).toBeInTheDocument();
    expect(paired).toEqual({ destination_id: 'h1', code: 'csdp_abc' });
    expect(within(destination).getByRole('button', { name: 'Send test' })).toBeEnabled();
    expect(within(destination).getByRole('button', { name: 'Pair again' })).toBeDisabled();
  });

  it('asks to save a new Chatstronomy destination before pairing it', async () => {
    server.use(http.get('/api/settings/alerts', () => HttpResponse.json(ok(loaded(off)))));
    render(<AlertSettings />, { wrapper: wrapper() });

    fireEvent.click(await screen.findByRole('button', { name: 'Add destination' }));
    fireEvent.change(
      within(screen.getByRole('region', { name: 'ntfy destination' })).getByRole('combobox', {
        name: 'Service',
      }),
      { target: { value: 'chatstronomy' } }
    );
    const destination = screen.getByRole('region', { name: 'Chatstronomy destination' });
    // The public Hub fills an empty address.
    expect(within(destination).getByRole('textbox', { name: /Address/ })).toHaveValue(
      'https://hub.chatstronomy.com'
    );
    expect(
      within(destination).getByText('Save the destination, then pair it with a code from the Hub.')
    ).toBeInTheDocument();
    expect(within(destination).getByRole('textbox', { name: /Pairing code/ })).toBeDisabled();
  });

  it('explains a server that cannot save', async () => {
    server.use(
      http.get('/api/settings/alerts', () => HttpResponse.json(ok(loaded(off, false))))
    );
    render(<AlertSettings />, { wrapper: wrapper() });
    expect(
      await screen.findByText(/started without a registry file/)
    ).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: /Goal reached/ })).toBeDisabled();
  });
});
