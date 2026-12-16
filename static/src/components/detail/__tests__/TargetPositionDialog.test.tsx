import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import TargetPositionDialog from '../TargetPositionDialog';
import type { TargetPositionPreview } from '../../../api/types';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });
const path = '/api/db/rig/targets/7/position-from-frames';

function preview(extra: Partial<TargetPositionPreview> = {}): TargetPositionPreview {
  return {
    target_id: 7, target_name: 'Medusa Nebula', status: 'ready',
    stored: { ra_deg: 110.64497, dec_deg: 14.08911 },
    frames: 12, solved: 10, agreeing: 10,
    measured: { ra_deg: 112.245, dec_deg: 13.331 },
    spread_arcsec: 14, short_side_arcsec: 904, move_arcsec: 6226, off_target_rejects: 4, off_target_kept: 0,
    ...extra,
  };
}

/** A paragraph whose whole text matches, across the elements inside it. */
const paragraph = (pattern: RegExp) => (_: string, element: Element | null) =>
  element?.tagName === 'P' && pattern.test(element.textContent ?? '');
const loaded = () => screen.findByText(paragraph(/is stored at/));

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  const onClose = vi.fn();
  render(<TargetPositionDialog dbId="rig" targetId={7} onClose={onClose} />, { wrapper });
  return onClose;
}

describe('Fixing a target position from its frames', () => {
  it('says which off-target rejects keep their grade', async () => {
    server.use(http.get(path, () => ok(preview({ off_target_rejects: 3, off_target_kept: 2 }))));
    mount();
    await loaded();
    expect(screen.getByText(paragraph(/^3 frames rejected as off target return to Pending/))).toBeInTheDocument();
    expect(screen.getByText(paragraph(/^2 frames rejected as off target keep their grade/)))
      .toHaveTextContent('2 frames rejected as off target keep their grade: no pixel solve shows them at the new position.');
  });

  it('shows where the frames point, then moves the target to the previewed position', async () => {
    const sent: unknown[] = [];
    server.use(
      http.get(path, () => ok(preview())),
      http.post(path, async ({ request }) => {
        sent.push(await request.json());
        return ok({
          result: 'moved', returned_to_pending: 4,
          preview: preview({ status: 'already_there', stored: { ra_deg: 112.245, dec_deg: 13.331 }, move_arcsec: 0, off_target_rejects: 0 }),
        });
      }),
    );
    mount();
    expect(await loaded()).toHaveTextContent('Medusa Nebula is stored at 07h 22m 34.8s · +14° 05′ 21″.');
    expect(screen.getByText(/10 of 10 solved frames point within 14″ of 07h 28m 58\.8s · \+13° 19′ 52″/)).toBeInTheDocument();
    expect(screen.getByText(/1\.73° from where it is now/)).toBeInTheDocument();
    expect(screen.getByText(/4 frames rejected as off target return to Pending/)).toBeInTheDocument();
    expect(screen.getByText(/2 frames have no plate solve from their pixels/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Move target' }));
    expect(await screen.findByText(paragraph(/^Moved/))).toHaveTextContent('4 frames rejected as off target are Pending again.');
    expect(sent).toEqual([{ from: preview().stored, to: preview().measured }]);
    expect(screen.getByRole('button', { name: 'Close' })).toBeInTheDocument();
  });

  it('shows the new preview when the target changed since the dialog opened', async () => {
    server.use(
      http.get(path, () => ok(preview())),
      http.post(path, () => ok({ result: 'changed', preview: preview({ move_arcsec: 3000 }) })),
    );
    mount();
    await loaded();
    fireEvent.click(screen.getByRole('button', { name: 'Move target' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('The target or its frames changed after you opened this dialog.');
    expect(screen.getByText(/50\.0′ from where it is now/)).toBeInTheDocument();
  });

  it.each([
    [{ status: 'no_solves', solved: 0, agreeing: 0, measured: null, move_arcsec: null } as const, /None of this target's 12 frames has a plate solve/],
    [{ status: 'frames_disagree', agreeing: 6 } as const, /Only 6 of 10 solved frames point within a quarter of a field/],
    [{ status: 'already_there', move_arcsec: 40 } as const, /Medusa Nebula is already within 40″ of where its frames point/],
  ])('explains why the target is not moved (%#)', async (extra, text) => {
    server.use(http.get(path, () => ok(preview(extra))));
    mount();
    expect(await screen.findByText(text)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Move target' })).toBeDisabled();
  });

  it('waits for an answer before closing while the move runs', async () => {
    let finish: (() => void) | undefined;
    server.use(
      http.get(path, () => ok(preview())),
      http.post(path, () => new Promise((resolve) => {
        finish = () => resolve(ok({ result: 'moved', returned_to_pending: 0, preview: preview({ status: 'already_there' }) }));
      })),
    );
    const onClose = mount();
    await loaded();
    fireEvent.click(screen.getByRole('button', { name: 'Move target' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Moving...' })).toBeDisabled());
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    finish?.();
    await screen.findByRole('button', { name: 'Close' });
  });
});
