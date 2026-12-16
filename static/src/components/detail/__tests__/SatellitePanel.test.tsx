import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import SatellitePanel from '../SatellitePanel';
import type { SatelliteAnalysisStatus } from '../../../api/types';

describe('SatellitePanel', () => {
  it('labels prediction evidence and exposes the high-risk track toggle', () => {
    const onToggleOverlay = vi.fn();
    const status = {
      orbital_elements_cached: true,
      analysis: {
        association: 'predicted_with_pixel_alignment',
        catalog: { source: 'cache.json', state: 'cached' },
        exposure: { duration_seconds: 120 },
        tracks: [{
          label: 'STARLINK-1234 · NORAD 54321',
          norad_id: 54321,
          risk_level: 'high',
          bright_trail_risk: 0.81,
          pixel_alignment: {
            status: 'detected',
            aligned_segments: [{
              start: { x: 0, y: 10 },
              end: { x: 100, y: 20 },
            }],
          },
        }],
        risk: {
          track_count: 1,
          potentially_bright_count: 1,
          high_risk_count: 1,
          maximum_bright_trail_risk: 0.81,
          pixel_alignment_attempted: true,
          pixel_aligned_count: 1,
          pixel_aligned_high_risk_count: 1,
          reject_recommended: true,
        },
      },
    } as SatelliteAnalysisStatus;

    render(
      <SatellitePanel
        status={status}
        isLoading={false}
        isPredicting={false}
        canPredict={true}
        overlayVisible={true}
        onToggleOverlay={onToggleOverlay}
        onPredict={vi.fn()}
      />
    );

    expect(screen.getByText(/The satellite names are possible identifications/i)).toBeInTheDocument();
    expect(screen.getByText(/pixel match · high/i)).toBeInTheDocument();
    expect(screen.getByText('1 high')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /STARLINK-1234/ })).toHaveAttribute(
      'href',
      'https://www.n2yo.com/satellite/?s=54321'
    );
    expect(screen.getByRole('link', { name: /STARLINK-1234/ })).toHaveAttribute('target', '_blank');
    fireEvent.click(screen.getByRole('button', { name: /Track identifiers on/ }));
    expect(onToggleOverlay).toHaveBeenCalledOnce();
  });

  it('folds to its crossings and keeps its badge', () => {
    const status = {
      orbital_elements_cached: true,
      analysis: {
        association: 'predicted_only',
        catalog: { source: 'cache.json', state: 'cached' },
        exposure: { duration_seconds: 120 },
        tracks: [],
        risk: {
          track_count: 2,
          potentially_bright_count: 1,
          high_risk_count: 1,
          maximum_bright_trail_risk: 0.7,
          pixel_alignment_attempted: false,
          pixel_aligned_count: 0,
          pixel_aligned_high_risk_count: 0,
          reject_recommended: false,
        },
      },
    } as unknown as SatelliteAnalysisStatus;
    const onToggleOpen = vi.fn();
    render(
      <SatellitePanel
        status={status}
        isLoading={false}
        isPredicting={false}
        canPredict={true}
        overlayVisible={false}
        onToggleOverlay={vi.fn()}
        onPredict={vi.fn()}
        open={false}
        onToggleOpen={onToggleOpen}
      />
    );
    const heading = screen.getByRole('button', { name: 'Satellite tracks 2 crossings · 1 bright' });
    expect(screen.getByText('Predicted')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Show track identifiers/ })).toBeNull();
    fireEvent.click(heading);
    expect(onToggleOpen).toHaveBeenCalledOnce();
  });

  it('offers on-demand prediction when no cached analysis exists', () => {
    const onPredict = vi.fn();
    render(
      <SatellitePanel
        status={{ orbital_elements_cached: false }}
        isLoading={false}
        isPredicting={false}
        canPredict={true}
        overlayVisible={false}
        onToggleOverlay={vi.fn()}
        onPredict={onPredict}
      />
    );
    fireEvent.click(screen.getByRole('button', { name: /Identify satellite tracks/ }));
    expect(onPredict).toHaveBeenCalledOnce();
  });

  it('does not let a cached-only viewer start a prediction', () => {
    const onPredict = vi.fn();
    render(
      <SatellitePanel
        status={{ orbital_elements_cached: false }}
        isLoading={false}
        isPredicting={false}
        canPredict={false}
        overlayVisible={false}
        onToggleOverlay={vi.fn()}
        onPredict={onPredict}
      />
    );

    const predict = screen.getByRole('button', { name: /Identify satellite tracks/ });
    expect(predict).toBeDisabled();
    fireEvent.click(predict);
    expect(onPredict).not.toHaveBeenCalled();
  });

  it('shows the requested epoch for a historical catalog response', () => {
    const status = {
      orbital_elements_cached: true,
      analysis: {
        association: 'predicted_not_pixel_detected',
        catalog: {
          source: 'https://satchecker.cps.iau.org/tools/tles-at-epoch/',
          provider: 'seiza_mirror',
          state: 'downloaded',
          query_epoch: '2025-10-18T12:52:12.790Z',
        },
        exposure: { duration_seconds: 60 },
        tracks: [],
        risk: {
          track_count: 0,
          potentially_bright_count: 0,
          high_risk_count: 0,
          maximum_bright_trail_risk: 0,
          pixel_alignment_attempted: true,
          pixel_aligned_count: 0,
          pixel_aligned_high_risk_count: 0,
          reject_recommended: false,
        },
      },
    } as unknown as SatelliteAnalysisStatus;

    render(
      <SatellitePanel
        status={status}
        isLoading={false}
        isPredicting={false}
        canPredict={true}
        overlayVisible={false}
        onToggleOverlay={vi.fn()}
        onPredict={vi.fn()}
      />
    );

    expect(screen.getByText('Elements for')).toBeInTheDocument();
    expect(screen.getByText('Element source')).toBeInTheDocument();
    expect(screen.getByText('Seiza mirror')).toBeInTheDocument();
    expect(screen.getByText(new Date('2025-10-18T12:52:12.790Z').toLocaleString()))
      .toBeInTheDocument();
  });
});
