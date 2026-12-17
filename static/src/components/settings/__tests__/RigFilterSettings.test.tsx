import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import type { CalibrationRigSettings as RigSettings, FilterChoices } from '../../../api/types';
import { server } from '../../../test/msw-server';
import RigFilterSettings from '../RigFilterSettings';

const RIG = '5a1e0000-0000-5000-8000-0000000000c3';

const CHOICES: FilterChoices = {
  lrgb: [{ value: 'chroma', label: 'Chroma LRGB' }, { value: 'antlia', label: 'Antlia LRGB-V Pro' }],
  narrowband: [{ value: 'chroma_3nm', label: 'Chroma 3 nm' }],
};

function rig(extra: Partial<RigSettings> = {}): RigSettings {
  return { rig_uuid: RIG, name: 'Scope 9 · ASI6200MM', databases: [], database_ids: [], frames: 40, rules: {}, ...extra };
}

function draw(shown: RigSettings) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  return render(<RigFilterSettings rig={shown} choices={CHOICES} />, { wrapper });
}

function recordSaves(): unknown[] {
  const sent: unknown[] = [];
  server.use(
    http.put(`/api/settings/calibration/rigs/${RIG}/filters`, async ({ request }) => {
      sent.push(await request.json());
      return HttpResponse.json({ success: true, data: { rules: {}, rigs: [] }, error: null });
    }),
  );
  return sent;
}

describe('RigFilterSettings', () => {
  it('saves the filters a person chooses', async () => {
    const sent = recordSaves();
    draw(rig());
    const save = screen.getByRole('button', { name: 'Save filters' });
    expect(save).toBeDisabled();
    fireEvent.change(screen.getByLabelText('LRGB filters'), { target: { value: 'chroma' } });
    fireEvent.click(save);
    await waitFor(() => expect(sent).toEqual([{ name: 'Scope 9 · ASI6200MM', lrgb: 'chroma' }]));
  });

  it('removes a set when it is put back to Not set', async () => {
    const sent = recordSaves();
    draw(rig({ filters: { lrgb: 'chroma', narrowband: 'chroma_3nm' } }));
    expect(screen.getByLabelText('LRGB filters')).toHaveValue('chroma');
    fireEvent.change(screen.getByLabelText('LRGB filters'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save filters' }));
    await waitFor(() =>
      expect(sent).toEqual([{ name: 'Scope 9 · ASI6200MM', narrowband: 'chroma_3nm' }]),
    );
  });

  it('shows why a save failed', async () => {
    server.use(
      http.put(`/api/settings/calibration/rigs/${RIG}/filters`, () =>
        HttpResponse.json(
          { success: false, data: null, error: 'The registry could not be saved.' },
          { status: 500 },
        ),
      ),
    );
    draw(rig());
    fireEvent.change(screen.getByLabelText('Narrowband filters'), { target: { value: 'chroma_3nm' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save filters' }));
    expect(await screen.findByRole('alert')).toBeInTheDocument();
  });
});
