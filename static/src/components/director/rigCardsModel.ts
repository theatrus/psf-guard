import type { FrameNumbers, NewestLight, NightFrame } from '../../api/types';

/** The URL parameter that shows **Rigs › Live** as a table. Cards show
 *  without it. */
export const LIVE_VIEW_PARAM = 'liveView';

export type LiveView = 'cards' | 'table';

export const liveViewOf = (value: string | null): LiveView => value === 'table' ? 'table' : 'cards';

/** How often a card reads its catalog's newest light, so a new light shows
 *  within a minute of the server receiving it. */
export const NEWEST_LIGHT_POLL_MS = 30_000;

/** Altitude in degrees for an airmass, using the plane-parallel
 *  atmosphere N.I.N.A.'s airmass assumes. */
export function altitudeFromAirmass(airmass: number): number {
  return 90 - Math.acos(Math.min(1, 1 / airmass)) * 180 / Math.PI;
}

/** When the newest light reached the server, or when it was captured for a
 *  frame PSF Guard did not receive itself. */
export function lightTime(light: Pick<NewestLight, 'received_at_ms' | 'captured_at_ms'>): { label: 'Received' | 'Captured'; at: number } {
  return light.received_at_ms != null
    ? { label: 'Received', at: light.received_at_ms }
    : { label: 'Captured', at: light.captured_at_ms };
}

/** Guiding RMS in arcseconds, or in guide pixels for a frame without a
 *  value in arcseconds. */
export function guidingText(numbers: Pick<FrameNumbers, 'guiding_rms_arcsec' | 'guiding_rms_pixels'>): string | null {
  if (numbers.guiding_rms_arcsec != null) return `${numbers.guiding_rms_arcsec.toFixed(2)}″`;
  if (numbers.guiding_rms_pixels != null) return `${numbers.guiding_rms_pixels.toFixed(2)} px`;
  return null;
}

/** The sensor's temperature, with the cooler's set point when recorded. */
export function cameraText(numbers: Pick<FrameNumbers, 'camera_temp_c' | 'camera_target_temp_c'>): string | null {
  if (numbers.camera_temp_c == null) return null;
  const temp = `${numbers.camera_temp_c.toFixed(1)} °C`;
  return numbers.camera_target_temp_c != null ? `${temp} (set ${numbers.camera_target_temp_c.toFixed(0)} °C)` : temp;
}

export interface TrendSeries {
  key: 'hfr' | 'guiding';
  label: string;
  /** SVG polyline points in a 0..width by 0..height box, oldest first. */
  points: string;
  /** The newest value as text, for the legend. */
  latest: string;
  min: number;
  max: number;
}

/** A guiding value for the chart: arcseconds when the night records them,
 *  else guide pixels, never the two mixed in one line. */
function guidingSeries(night: NightFrame[]): { unit: '″' | ' px'; values: (number | null)[] } {
  const arcsec = night.some(frame => frame.guiding_rms_arcsec != null);
  return arcsec
    ? { unit: '″', values: night.map(frame => frame.guiding_rms_arcsec ?? null) }
    : { unit: ' px', values: night.map(frame => frame.guiding_rms_pixels ?? null) };
}

/** HFR and guiding RMS over the night, each scaled to its own range and
 *  placed by capture time. A series with fewer than two values is left
 *  out. */
export function trendSeries(night: NightFrame[], width: number, height: number): TrendSeries[] {
  if (night.length < 2) return [];
  const start = night[0].captured_at_ms;
  const span = Math.max(1, night[night.length - 1].captured_at_ms - start);
  const guiding = guidingSeries(night);
  const wanted: { key: TrendSeries['key']; label: string; unit: string; values: (number | null)[] }[] = [
    { key: 'hfr', label: 'HFR', unit: '', values: night.map(frame => frame.hfr ?? null) },
    { key: 'guiding', label: 'Guiding RMS', unit: guiding.unit, values: guiding.values },
  ];
  return wanted.flatMap(series => {
    const present = series.values.flatMap((value, index) => value == null ? [] : [{ value, at: night[index].captured_at_ms }]);
    if (present.length < 2) return [];
    const min = Math.min(...present.map(point => point.value));
    const max = Math.max(...present.map(point => point.value));
    const range = max - min || 1;
    const points = present.map(point => {
      const x = (point.at - start) / span * width;
      // Leave a pixel at the top and bottom so the line is not clipped.
      const y = 1 + (1 - (point.value - min) / range) * (height - 2);
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    }).join(' ');
    const latest = present[present.length - 1].value;
    return [{ key: series.key, label: series.label, points, latest: `${latest.toFixed(2)}${series.unit}`, min, max }];
  });
}
