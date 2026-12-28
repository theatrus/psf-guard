import { type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import DirectorDashboard from '../DirectorDashboard';
import { altitudeFromAirmass, cameraText, guidingText, lightTime, trendSeries } from '../rigCardsModel';
import type { DirectorRigStatusView, NewestLights, NightFrame } from '../../../api/types';

const ok = (data: unknown) => ({ success: true, data, error: null });
const NOW = 1_800_000_000_000;
const noWeather = (rig_id: string): DirectorRigStatusView['weather'] => ({
  rig_id, site_id: null, evaluated_at_ms: NOW, cloud_threshold_percent: 30, dew_limit_celsius: null, reported: null, forecast: null,
  reported_cloud: { state: 'unknown', reason: 'no_site', valid_for_ms: 30_000 },
  forecast_conditions: { state: 'unknown', reason: 'no_site', valid_for_ms: 30_000 },
});
const base = (id: string, name: string, slug: string | null): DirectorRigStatusView => ({
  rig: { id, name, revision: 1 }, catalog_slug: slug, catalog_name: name, status: null, status_age_ms: null, status_stale: false, checkins: [],
  contacts: { program_pull: null, check_in: null, status: null }, connectivity: { state: 'online', last_contact_ms: NOW - 20_000, age_ms: 20_000 },
  assignments: [], pending_receipts: 0, active_projects: 2, weather: noWeather(id), recent_operations: [], sync: null,
  reach: { planning_pulled_ms: null, grades_pulled_ms: null, merged_ms: null, scheduling_applied_ms: null, changes_waiting: false, problems: [] },
  report: null, exposing: false, running: false,
});
const north: DirectorRigStatusView = {
  ...base('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', 'North dome', 'north-dome'),
  status: { rig_id: 'a', session_id: 's1', reported_at_ms: NOW - 20_000, received_at_ms: NOW - 20_000,
    payload: { phase: 'exposing', target_name: 'Test nebula', pointing: { ra_degrees: 83.82, dec_degrees: -5.39 }, errors: ['guide star lost once'] } },
  status_age_ms: 20_000, report: 'director', exposing: true, running: true,
};
const south: DirectorRigStatusView = {
  ...base('bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb', 'South roof', 'south-roof'),
  sync: { last_contact_ms: NOW - 30_000, plugin_version: '1.0', latest_action: null, problems: [], sequence_stale: false,
    sequence: { session_id: 's', reported_at_ms: NOW - 30_000, received_at_ms: NOW - 30_000, fresh_for_ms: 120_000, running: true,
      activity: { kind: 'exposing', target_name: 'Test galaxy', filter: 'L', exposure_seconds: 120, completed: 3, total: 20 },
      recent: { meridian_flip_ms: NOW - 3_600_000 } } },
};
const frame = (id: number, minutes: number, hfr: number | null, rms: number | null): NightFrame => ({
  id, captured_at_ms: NOW - minutes * 60_000, filter_name: 'Ha', grading_status: 'accepted', hfr, stars: 500, guiding_rms_arcsec: rms, guiding_rms_pixels: null,
});
const northLights: NewestLights = {
  newest: {
    id: 42, captured_at_ms: NOW - 300_000, received_at_ms: NOW - 120_000, project_id: 3, target_id: 7, target_name: 'Test nebula', project_name: 'Test project',
    filter_name: 'Ha', exposure_seconds: 300, grading_status: 'accepted',
    numbers: { hfr: 2.25, stars: 812, guiding_rms_arcsec: 0.61, guiding_rms_pixels: 0.4, camera_temp_c: -9.8, camera_target_temp_c: -10, airmass: 2, pier_side: 'West' },
  },
  night: [frame(40, 25, 2.1, 0.5), frame(41, 15, 2.4, 0.7), frame(42, 5, 2.25, 0.61)],
};

function Where() {
  const location = useLocation();
  return <output data-testid="where">{location.pathname}{location.search}</output>;
}

function mount(rows: DirectorRigStatusView[], entry = '/rigs?db=north-dome') {
  server.use(
    http.get('/api/director/v1/rigs/status', () => HttpResponse.json(ok(rows))),
    http.get('/api/db/north-dome/images/newest', () => HttpResponse.json(ok(northLights))),
    http.get('/api/db/south-roof/images/newest', () => HttpResponse.json(ok({ newest: null, night: [] }))),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}><MemoryRouter initialEntries={[entry]}>{children}<Where /></MemoryRouter></QueryClientProvider>;
  }
  return render(<DirectorDashboard />, { wrapper: Wrapper });
}

describe('Rig cards on Rigs › Live', () => {
  beforeEach(() => { vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(NOW); });
  afterEach(() => vi.useRealTimers());

  it("shows each rig as a card with its newest light, numbers, trend and problems", async () => {
    mount([north, south]);
    const card = await screen.findByRole('article', { name: 'North dome' });
    expect(within(card).getByText('Online')).toBeInTheDocument();
    expect(within(card).getByText('1 problem')).toBeInTheDocument();
    expect(within(card).getByText('guide star lost once')).toBeInTheDocument();
    expect(within(card).getByText(/^exposing, Test nebula/)).toBeInTheDocument();
    // The newest light links to Images with the catalog in the URL, and is
    // labeled with when the server received it.
    const open = await within(card).findByRole('link', { name: 'Open the newest light, Test nebula, Ha' });
    expect(open.getAttribute('href')).toMatch(/^\/detail\/42\?db=north-dome&project=3&target=7/);
    expect(within(card).getByText(/Received 2 min ago/)).toBeInTheDocument();
    const numbers = (label: string) => within(card).getByText(label, { selector: 'dt' }).nextElementSibling?.textContent;
    expect(numbers('Guiding RMS')).toBe('0.61″');
    expect(numbers('Camera')).toBe('-9.8 °C (set -10 °C)');
    expect(numbers('Stars')).toBe('812');
    expect(numbers('HFR')).toBe('2.25');
    expect(numbers('Altitude')).toBe('30° at capture');
    expect(numbers('Pointing')).toBeTruthy();
    expect(within(card).getByRole('img', { name: /Over 3 frames that night: HFR 2.10 to 2.40; Guiding RMS 0.50 to 0.70/ })).toBeInTheDocument();

    // A Sync rig with no lights yet says so, and shows the last meridian flip.
    const other = screen.getByRole('article', { name: 'South roof' });
    expect(await within(other).findByText('No lights yet')).toBeInTheDocument();
    expect(within(other).getByTestId('sync-sequence')).toHaveTextContent('Test galaxy');
    expect(within(other).getByText('Meridian flip', { selector: 'dt' }).nextElementSibling).toHaveTextContent('1 h ago');
    expect(within(other).queryByText(/problem/)).toBeNull();
  });

  it('puts the running rigs first, apart from the others', async () => {
    const off = { ...base('cccccccc-cccc-4ccc-8ccc-cccccccccccc', 'East pier', null), connectivity: { state: 'offline' as const, last_contact_ms: NOW - 9_000_000, age_ms: 9_000_000 } };
    mount([off, { ...south, report: 'sync', exposing: true, running: true }]);
    const running = await screen.findByRole('region', { name: 'Running (1)' });
    expect(within(running).getByRole('article', { name: 'South roof' })).toBeInTheDocument();
    const others = screen.getByRole('region', { name: 'Not running (1)' });
    expect(within(others).getByRole('article', { name: 'East pier' })).toBeInTheDocument();
    expect(running.compareDocumentPosition(others) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('switches to the table and keeps the choice in the URL', async () => {
    mount([north]);
    await screen.findByTestId('rig-cards');
    expect(screen.getByRole('button', { name: 'Cards' })).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(screen.getByRole('button', { name: 'Table' }));
    expect(await screen.findByTestId('director-dashboard')).toBeInTheDocument();
    expect(screen.queryByTestId('rig-cards')).toBeNull();
    expect(screen.getByTestId('where')).toHaveTextContent('/rigs?db=north-dome&liveView=table');
    fireEvent.click(screen.getByRole('button', { name: 'Cards' }));
    expect(await screen.findByTestId('rig-cards')).toBeInTheDocument();
    expect(screen.getByTestId('where')).toHaveTextContent(/^\/rigs\?db=north-dome$/);
  });
});

describe('rig card values', () => {
  it('reads altitude from airmass', () => {
    expect(altitudeFromAirmass(1)).toBeCloseTo(90);
    expect(altitudeFromAirmass(2)).toBeCloseTo(30);
  });

  it('labels a light by receipt when the server received it, else by capture', () => {
    expect(lightTime({ received_at_ms: 5, captured_at_ms: 1 })).toEqual({ label: 'Received', at: 5 });
    expect(lightTime({ received_at_ms: null, captured_at_ms: 1 })).toEqual({ label: 'Captured', at: 1 });
  });

  it('prefers guiding in arcseconds and gives the cooler set point', () => {
    expect(guidingText({ guiding_rms_arcsec: null, guiding_rms_pixels: 0.456 })).toBe('0.46 px');
    expect(guidingText({ guiding_rms_arcsec: null, guiding_rms_pixels: null })).toBeNull();
    expect(cameraText({ camera_temp_c: -5, camera_target_temp_c: null })).toBe('-5.0 °C');
    expect(cameraText({ camera_temp_c: null, camera_target_temp_c: -10 })).toBeNull();
  });

  it('draws each series over its own range by capture time, and leaves out a series without two values', () => {
    const night = [frame(1, 20, 2, null), frame(2, 10, 3, 0.8), frame(3, 0, 2.5, null)];
    const series = trendSeries(night, 100, 10);
    expect(series.map(line => line.key)).toEqual(['hfr']);
    expect(series[0].points).toBe('0.0,9.0 50.0,1.0 100.0,5.0');
    expect(series[0].latest).toBe('2.50');
    expect(trendSeries([frame(1, 0, 2, 0.5)], 100, 10)).toEqual([]);
  });

  it('charts guide pixels when the night records no arcseconds', () => {
    const night = [{ ...frame(1, 10, null, null), guiding_rms_pixels: 0.4 }, { ...frame(2, 0, null, null), guiding_rms_pixels: 0.6 }];
    const [line] = trendSeries(night, 100, 10);
    expect(line.key).toBe('guiding');
    expect(line.latest).toBe('0.60 px');
  });
});
