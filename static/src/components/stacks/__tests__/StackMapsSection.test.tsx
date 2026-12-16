import { describe, expect, it, vi, beforeEach } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import StackMapsSection from '../StackMapsSection';
import { shadeMap } from '../stackMapShade';
import type { StackMaps } from '../../../api/types';

const getStackPreviewMaps = vi.hoisted(() => vi.fn());
vi.mock('../../../api/client', () => ({ apiClient: { getStackPreviewMaps } }));

const maps: StackMaps = {
  version: 1,
  stack_width: 6000,
  stack_height: 4000,
  width: 2,
  height: 2,
  channels: 1,
  accepted_frames: 48,
  coverage: [12, 48, 48, 48],
  rejected: [0, 0.5, 0.25, 3],
};

function open() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <StackMapsSection dbId="main" jobId="job" groupIndex={0} revision="1" label="Lantern Field Ha stack" />
    </QueryClientProvider>
  );
  const section = screen.getByRole('group', { name: 'Lantern Field Ha stack coverage and rejection maps' });
  // jsdom does not open a details element on a click.
  (section as HTMLDetailsElement).open = true;
  fireEvent(section, new Event('toggle'));
}

describe('StackMapsSection', () => {
  beforeEach(() => {
    getStackPreviewMaps.mockReset();
  });

  it('reads no maps until the section is opened', () => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <StackMapsSection dbId="main" jobId="job" groupIndex={0} revision="1" label="Lantern Field Ha stack" />
      </QueryClientProvider>
    );
    expect(getStackPreviewMaps).not.toHaveBeenCalled();
  });

  it('shows both maps with what their shades mean', async () => {
    getStackPreviewMaps.mockResolvedValue(maps);
    open();
    expect(await screen.findByRole('img', { name: 'Lantern Field Ha stack: coverage map' })).toBeInTheDocument();
    expect(screen.getByRole('img', { name: 'Lantern Field Ha stack: rejected samples map' })).toBeInTheDocument();
    expect(screen.getByText('12 to 48 of 48 frames reached each part. White is the most.')).toBeInTheDocument();
    expect(screen.getByText('Up to 3 samples left out per pixel. White is 3 or more.')).toBeInTheDocument();
    expect(getStackPreviewMaps).toHaveBeenCalledWith('main', 'job', 0);
  });

  it('says so in words when every part has every frame', async () => {
    getStackPreviewMaps.mockResolvedValue({
      ...maps,
      accepted_frames: 3,
      coverage: [3, 3.0000001, 3, 3],
      rejected: [0, 0.016, 0.004, 0],
    });
    open();
    expect(await screen.findByText('All 3 frames reached every part.')).toBeInTheDocument();
    expect(screen.getByText('Up to 0.016 samples left out per pixel. White is 0.016 or more.')).toBeInTheDocument();
  });

  it('explains a stack that has no maps', async () => {
    getStackPreviewMaps.mockResolvedValue(null);
    open();
    expect(
      await screen.findByText('PSF Guard has no maps for this stack. Rebuild the stack to get them.')
    ).toBeInTheDocument();
  });

  it('shows why the maps could not be loaded', async () => {
    getStackPreviewMaps.mockRejectedValue(new Error('Network Error'));
    open();
    expect(await screen.findByRole('alert')).toHaveTextContent('The maps could not be loaded: Network Error');
  });
});

describe('shadeMap', () => {
  it('takes the mean of a color stack’s channels', () => {
    const shaded = shadeMap([3, 6, 9, 0, 0, 0], 2, 1, 3);
    expect(Array.from(shaded.values)).toEqual([6, 0]);
    expect(shaded.lowest).toBe(0);
    expect(shaded.highest).toBe(6);
    expect(shaded.white).toBe(6);
  });

  it('draws white below the highest cell when a few cells are far above the rest', () => {
    const values = Array.from({ length: 200 }, (_, cell) => (cell === 199 ? 500 : 1 + (cell % 4)));
    const shaded = shadeMap(values, 20, 10, 1, 0.99);
    expect(shaded.highest).toBe(500);
    expect(shaded.white).toBe(4);
  });

  it('keeps white at the highest cell when most cells are zero', () => {
    const values = Array.from({ length: 200 }, (_, cell) => (cell === 0 ? 2 : 0));
    expect(shadeMap(values, 20, 10, 1, 0.99).white).toBe(2);
  });
});
