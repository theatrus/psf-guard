import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import type { StackMethod } from '../../../api/types';
import StackMethodSettings from '../StackMethodSettings';
import choices from '../../../__fixtures__/stack-method-choices.json';

const recommended: StackMethod = {
  normalization: 'local_background',
  weighting: 'noise',
  registration: 'quadratic',
  interpolation: 'lanczos3',
  bayer_drizzle: false,
  reference: 'auto',
  final_pass: 'reintegrate',
  reference_rotation_margin_degrees: 1,
};

const classic: StackMethod = {
  normalization: 'global',
  weighting: 'equal',
  registration: 'similarity',
  interpolation: 'bilinear',
  bayer_drizzle: false,
  reference: 'best_graded',
  final_pass: 'reintegrate',
  reference_rotation_margin_degrees: 1,
};

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null, status: 'ready' });
}

function mockServer(initial: StackMethod) {
  let stored = initial;
  const saved: StackMethod[] = [];
  server.use(
    http.get('/api/settings/stacking/method', () => ok({ method: stored, recommended, classic, max_reference_rotation_margin_degrees: 5, choices })),
    http.put('/api/settings/stacking/method', async ({ request }) => {
      stored = (await request.json()) as StackMethod;
      saved.push(stored);
      return ok({ method: stored, recommended, classic, max_reference_rotation_margin_degrees: 5, choices });
    })
  );
  return saved;
}

function renderSettings() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const Wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  return render(<StackMethodSettings />, { wrapper: Wrapper });
}

describe('StackMethodSettings', () => {
  it("starts on Seiza's recommendation and saves one change as a whole method", async () => {
    const saved = mockServer(recommended);
    renderSettings();
    expect(await screen.findByText('Now: Recommended')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Recommended' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('radio', { name: /^Local background/ })).toBeChecked();
    expect(screen.getByRole('radio', { name: /^Reintegrate/ })).toBeChecked();

    await userEvent.click(screen.getByRole('radio', { name: /^Bilinear/ }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({ ...recommended, interpolation: 'bilinear' });
    expect(await screen.findByText('Now: Custom')).toBeInTheDocument();
  });

  it('offers a draft without the final pass, and the classic method', async () => {
    const saved = mockServer(recommended);
    renderSettings();
    await userEvent.click(await screen.findByRole('button', { name: 'Draft' }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({ ...recommended, final_pass: 'draft' });
    expect(await screen.findByText('Now: Draft')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: /^Draft/ })).toBeChecked();

    await userEvent.click(screen.getByRole('button', { name: 'Classic' }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toEqual(classic);
  });

  it('turns Bayer drizzle on, and a preset keeps it', async () => {
    const saved = mockServer(recommended);
    renderSettings();
    await userEvent.click(await screen.findByRole('radio', { name: /^Bayer drizzle/ }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].bayer_drizzle).toBe(true);
    expect(await screen.findByText('Now: Recommended')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Classic' }));
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1]).toEqual({ ...classic, bayer_drizzle: true });
  });

  it('drizzles at a chosen scale and drop size, which need the final pass', async () => {
    const saved = mockServer({ ...recommended, final_pass: 'draft' });
    renderSettings();
    const dropSize = await screen.findByRole('radio', { name: /^0\.7/ });
    expect(dropSize).toBeDisabled();

    // A scale turns the final pass back on.
    await userEvent.click(screen.getByRole('radio', { name: /^2×/ }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({ ...recommended, drizzle: { scale: 2 } });
    expect(await screen.findByText('Now: Recommended')).toBeInTheDocument();

    await waitFor(() => expect(dropSize).toBeEnabled());
    await userEvent.click(dropSize);
    await waitFor(() => expect(saved).toHaveLength(2));
    expect(saved[1].drizzle).toEqual({ scale: 2, drop_shrink: 0.7 });

    // Draft has no final pass, so it has no drizzle.
    await userEvent.click(screen.getByRole('radio', { name: /^Draft/ }));
    await waitFor(() => expect(saved).toHaveLength(3));
    expect(saved[2]).toEqual({ ...recommended, final_pass: 'draft' });
  });

  it('saves the orientation group margin when the field loses focus, and refuses one past the limit', async () => {
    const saved = mockServer(recommended);
    renderSettings();
    const margin = await screen.findByRole('spinbutton', { name: /Degrees, 0 to 5/ });
    expect(margin).toHaveValue(1);

    await userEvent.clear(margin);
    await userEvent.type(margin, '2.5');
    expect(saved).toHaveLength(0);
    await userEvent.tab();
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]).toEqual({ ...recommended, reference_rotation_margin_degrees: 2.5 });
    expect(await screen.findByText('Now: Custom')).toBeInTheDocument();

    await userEvent.clear(margin);
    await userEvent.type(margin, '7{Enter}');
    expect(saved).toHaveLength(1);
    expect(margin).toHaveValue(2.5);
  });

  it('turns the margin off while the best-graded frame is the reference', async () => {
    mockServer(classic);
    renderSettings();
    expect(await screen.findByRole('spinbutton', { name: /Degrees, 0 to 5/ })).toBeDisabled();
  });

  describe('Method details', () => {
    beforeEach(() => window.localStorage.removeItem('psf-guard.stack-method.sections'));
    afterEach(() => window.localStorage.removeItem('psf-guard.stack-method.sections'));

    const details = async () => (await screen.findByText('Method details')).closest('details')!;

    it('collapses the single choices under a summary of them while a preset holds', async () => {
      mockServer(recommended);
      renderSettings();
      const section = await details();
      expect(section.open).toBe(false);
      expect(section).toHaveTextContent(
        'Final pass: Reintegrate · Normalization: Local background · Frame weights: By noise · ' +
          'Reference frame: Chosen by Seiza · Margin: 1° · Registration: Quadratic · Resampling: Lanczos-3'
      );
      // The drizzle stays in sight.
      expect(screen.getByRole('radio', { name: /^Off/ }).closest('details')).toBeNull();

      // Opened, it stays open in this browser.
      section.open = true;
      fireEvent(section, new Event('toggle'));
      await waitFor(() =>
        expect(JSON.parse(window.localStorage.getItem('psf-guard.stack-method.sections')!)).toEqual({
          method_details: true,
        })
      );
      expect(section).not.toHaveTextContent('Final pass: Reintegrate ·');
    });

    it('opens by itself for a custom method, and stays as a person leaves it', async () => {
      mockServer({ ...recommended, interpolation: 'bilinear' });
      const { unmount } = renderSettings();
      const section = await details();
      expect(section.open).toBe(true);

      section.open = false;
      fireEvent(section, new Event('toggle'));
      await waitFor(() =>
        expect(window.localStorage.getItem('psf-guard.stack-method.sections')).toBe('{"method_details":false}')
      );
      unmount();
      renderSettings();
      const again = await details();
      expect(again.open).toBe(false);
      expect(again).toHaveTextContent('Resampling: Bilinear');
    });
  });
});
