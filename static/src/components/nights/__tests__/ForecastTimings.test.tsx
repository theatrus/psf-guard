import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import ForecastTimings from '../ForecastTimings';

const source = (scope: 'global' | 'site' | 'rig') => ({ scope, id: 'x', revision: 1 });

describe('Forecast timings', () => {
  it('lists each time with the scope that set it, and autofocus with its interval', () => {
    render(<ForecastTimings timing={{
      values: { download_seconds: 4.5, dither_seconds: 25, target_change_seconds: 90, filter_change_seconds: 10, autofocus_seconds: 180, autofocus_every_minutes: 60 },
      sources: { download_seconds: source('rig'), dither_seconds: source('global'), autofocus_every_minutes: source('site') },
    }} />);
    expect(screen.getByRole('note', { name: 'Forecast timings' })).toHaveTextContent(
      'Forecast times: download 4.5 s (rig) · dither 25 s (every rig) · target change 90 s · filter change 10 s · autofocus 180 s every 60 min (site).');
  });
});
