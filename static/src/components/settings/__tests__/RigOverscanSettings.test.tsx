import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import type { CalibrationRigSettings as RigSettings } from '../../../api/types';
import { server } from '../../../test/msw-server';
import RigOverscanSettings from '../RigOverscanSettings';

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const RIG = '5a1e0000-0000-5000-8000-0000000000c3';

function rig(extra: Partial<RigSettings> = {}): RigSettings {
  return {
    rig_uuid: RIG,
    name: 'RASA 8 · QHY600M',
    detail: '9600×6422 · bin 1×1',
    databases: ['Observatory'],
    database_ids: ['observatory'],
    frames: 40,
    rules: {},
    camera: 'QHY600M',
    sensor: { width: 9600, height: 6422, binning_x: 1, binning_y: 1 },
    ...extra,
  };
}

const settings = (rigs: RigSettings[]) => ({ success: true, data: { rules: {}, rigs }, error: null });

describe('RigOverscanSettings', () => {
  it('saves the optical area, overscan regions, level and viewer choice', async () => {
    let sent: unknown = null;
    server.use(
      http.put(`/api/settings/calibration/rigs/${RIG}/overscan`, async ({ request }) => {
        sent = await request.json();
        return HttpResponse.json(settings([rig()]));
      }),
    );
    render(<RigOverscanSettings rig={rig()} />, { wrapper: wrapper() });
    expect(screen.getByText(/each 9600×6422/)).toBeInTheDocument();
    const save = screen.getByRole('button', { name: 'Save overscan' });
    // Disabled until there is an optical area to keep.
    expect(save).toBeDisabled();
    expect(screen.getByLabelText(/Overscan level/)).toBeDisabled();

    fireEvent.change(screen.getByLabelText(/Optical area/), { target: { value: ' [25:9600,1:6388] ' } });
    fireEvent.change(screen.getByLabelText(/Overscan regions/), {
      target: { value: '[1:20,1:6388]\n\n' },
    });
    fireEvent.change(screen.getByLabelText(/Overscan level/), { target: { value: 'row' } });
    expect(screen.getByLabelText(/Hide overscan in the viewer/)).toBeChecked();
    fireEvent.click(save);
    await waitFor(() =>
      expect(sent).toEqual({
        name: 'RASA 8 · QHY600M',
        image: '[25:9600,1:6388]',
        bias: ['[1:20,1:6388]'],
        level: 'row',
        hide_in_viewer: true,
      }),
    );
  });

  it('shows why the server refused a section', async () => {
    server.use(
      http.put(`/api/settings/calibration/rigs/${RIG}/overscan`, () =>
        HttpResponse.json(
          { success: false, data: null, error: 'optical area [1:9700,1:6388] does not fit a 9600x6422 sensor' },
          { status: 400 },
        ),
      ),
    );
    render(<RigOverscanSettings rig={rig()} />, { wrapper: wrapper() });
    fireEvent.change(screen.getByLabelText(/Optical area/), { target: { value: '[1:9700,1:6388]' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save overscan' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('does not fit a 9600x6422 sensor');
  });

  it('removes a saved setting', async () => {
    let removed = false;
    server.use(
      http.delete(`/api/settings/calibration/rigs/${RIG}/overscan`, () => {
        removed = true;
        return HttpResponse.json(settings([rig()]));
      }),
    );
    const saved = rig({
      overscan: { image: '[25:9600,1:6388]', bias: ['[1:20,1:6388]'], level: 'frame', hide_in_viewer: false },
    });
    render(<RigOverscanSettings rig={saved} />, { wrapper: wrapper() });
    expect(screen.getByLabelText(/Optical area/)).toHaveValue('[25:9600,1:6388]');
    expect(screen.getByLabelText(/Hide overscan in the viewer/)).not.toBeChecked();
    // Nothing changed: nothing to save.
    expect(screen.getByRole('button', { name: 'Save overscan' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Remove overscan' }));
    await waitFor(() => expect(removed).toBe(true));
  });

  it('explains a rig whose frames record no size', () => {
    render(<RigOverscanSettings rig={rig({ sensor: undefined })} />, { wrapper: wrapper() });
    expect(screen.getByText(/record no frame size/)).toBeInTheDocument();
    expect(screen.getByLabelText(/Optical area/)).toBeDisabled();
  });
});
