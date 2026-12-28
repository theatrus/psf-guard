import { type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { http, HttpResponse } from 'msw';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import DirectorDashboard from '../DirectorDashboard';
import { describeNow, formatAge, statusIsStale } from '../dashboardModel';
import type { DirectorRigStatusView } from '../../../api/types';

const ok = (data: unknown) => ({ success: true, data, error: null });
const NOW = 1_800_000_000_000;
const rig = (id: string, name: string): DirectorRigStatusView['rig'] => ({ id, name, revision: 1 });
const project = { id: 'pppppppp-pppp-4ppp-8ppp-pppppppppppp', name: 'Test nebula', revision: 1 };
/** What the server sends for a rig with no site: nothing to judge the sky by. */
const noWeather = (rig_id: string): DirectorRigStatusView['weather'] => ({
  rig_id, site_id: null, evaluated_at_ms: NOW, cloud_threshold_percent: 30, dew_limit_celsius: null, reported: null, forecast: null,
  reported_cloud: { state: 'unknown', reason: 'no_site', valid_for_ms: 30_000 },
  forecast_conditions: { state: 'unknown', reason: 'no_site', valid_for_ms: 30_000 },
});
const noReach: DirectorRigStatusView['reach'] = { planning_pulled_ms: null, grades_pulled_ms: null, merged_ms: null, scheduling_applied_ms: null, changes_waiting: false, problems: [] };
const online: DirectorRigStatusView = {
  rig: rig('aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', 'Refractor'), catalog_slug: 'refractor', catalog_name: 'Small refractor',
  status: { rig_id: 'a', session_id: 's1', reported_at_ms: NOW - 40_000, received_at_ms: NOW - 40_000,
    payload: { phase: 'exposing', target_name: 'Test nebula r1c1', operation: 'exposure', operation_started_ms: NOW - 200_000, queue_depth: 2, errors: ['guider lost the star once'] } },
  status_age_ms: 40_000, status_stale: false, checkins: [],
  contacts: { program_pull: { at_ms: NOW - 3_600_000, detail: 'abcdef0123456789' }, check_in: { at_ms: NOW - 120_000, detail: 'ledger-1' }, status: { at_ms: NOW - 40_000, detail: 's1' } },
  connectivity: { state: 'online', last_contact_ms: NOW - 40_000, age_ms: 40_000 }, assignments: [{ project, activation_revision: 2, applied_at_ms: NOW - 86_400_000 }], pending_receipts: 5, active_projects: 3,
  weather: noWeather('a'), recent_operations: [], sync: null, reach: noReach, report: 'director', exposing: true, running: true,
};
const quiet: DirectorRigStatusView = {
  rig: rig('bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb', 'Big SCT'), catalog_slug: 'big-sct', catalog_name: 'Big SCT',
  status: { rig_id: 'b', session_id: 's9', reported_at_ms: NOW - 3_000_000, received_at_ms: NOW - 3_000_000, payload: { phase: 'exposing' } },
  status_age_ms: 3_000_000, status_stale: true, checkins: [],
  contacts: { program_pull: null, check_in: null, status: { at_ms: NOW - 3_000_000, detail: 's9' } },
  connectivity: { state: 'offline', last_contact_ms: NOW - 3_000_000, age_ms: 3_000_000 }, assignments: [], pending_receipts: 0,
  active_projects: null, weather: noWeather('b'), recent_operations: [], sync: null, reach: noReach, report: 'director', exposing: false, running: false,
};
const never: DirectorRigStatusView = {
  rig: rig('cccccccc-cccc-4ccc-8ccc-cccccccccccc', 'Desert'), catalog_slug: 'desert', catalog_name: 'Desert copy', status: null, status_age_ms: null, status_stale: false, checkins: [],
  contacts: { program_pull: null, check_in: null, status: null }, connectivity: { state: 'never', last_contact_ms: null, age_ms: null }, assignments: [], pending_receipts: 0,
  active_projects: null, weather: noWeather('c'), recent_operations: [], sync: null, reach: noReach, report: null, exposing: false, running: false,
};

function mount(rows: DirectorRigStatusView[], entry = '/director?db=refractor&liveView=table') {
  server.use(http.get('/api/director/v1/rigs/status', () => HttpResponse.json(ok(rows))));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}><MemoryRouter initialEntries={[entry]}>{children}</MemoryRouter></QueryClientProvider>;
  }
  return render(<DirectorDashboard />, { wrapper: Wrapper });
}

describe('Director live dashboard', () => {
  beforeEach(() => { vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(NOW); });
  afterEach(() => vi.useRealTimers());

  it('shows each rig with its connectivity, what it is doing, contact ages and assignments', async () => {
    mount([online, quiet, never]);
    expect(await screen.findByTestId('director-dashboard')).toBeInTheDocument();
    expect(screen.getByText('Online')).toBeInTheDocument();
    expect(screen.getByText('exposing, Test nebula r1c1, exposure for 3 min, 2 queued')).toBeInTheDocument();
    expect(screen.getByText('guider lost the star once')).toBeInTheDocument();
    expect(screen.getByText(/5 saved, ungraded/)).toBeInTheDocument();
    expect(screen.getAllByText('Director')[0]).toHaveAttribute('title', expect.stringContaining('(rev abcdef01)'));
    // Projects link to the database's Active projects in the Library.
    expect(screen.getByRole('link', { name: '3 active' })).toHaveAttribute('href', '/?db=refractor&dbfilter=refractor&show=active');
    // An old report is history, not the present.
    expect(screen.getByText('Offline')).toBeInTheDocument();
    expect(screen.getByText('exposing (stale, reported 50 min ago)')).toBeInTheDocument();
    expect(screen.getByText('Never seen')).toBeInTheDocument();
    expect(screen.getByText('No report yet')).toBeInTheDocument();
    // Director's line appears once the plugin has called, with what it has not done yet.
    // Each rig lists the plugins that have called; the ages are in the tooltip.
    const plugins = screen.getAllByTestId('rig-plugins');
    expect(plugins[1]).toHaveTextContent(/^PluginsDirector/);
    expect(within(plugins[1]).getByText('Director')).toHaveAttribute('title', 'Program pull never, check-in never, status report 50 min ago');
    expect(plugins[2]).toHaveTextContent('No plugin has called');
    expect(screen.getAllByRole('columnheader').map(header => header.textContent)).toEqual(['Rig', 'Now', 'Weather', 'Plugins', 'Projects', 'Tonight']);
    expect(screen.getAllByRole('link', { name: 'Active projects' })).toHaveLength(2);
  });

  it('does not label shared Live monitoring as a Director beta', async () => {
    mount([online]);
    expect(await screen.findByRole('heading', { name: 'Live' })).toBeInTheDocument();
    expect(screen.queryByText('Early beta')).not.toBeInTheDocument();
  });

  it('credits the forecast provider once, at the foot of the page', async () => {
    const forecast = { provider: 'open_meteo' as const, attribution: 'Weather data by Open-Meteo.com (CC BY 4.0)', fetched_at_ms: NOW, expires_at_ms: NOW + 3_600_000, fresh: true,
      hour: { start_ms: NOW, end_ms: NOW + 3_600_000, cloud_total: 10, cloud_low: null, cloud_mid: null, cloud_high: null, temperature_celsius: 7, dew_point_celsius: 6, humidity_percent: 93 } };
    const weather = (rig_id: string) => ({ rig_id, site_id: 'site', evaluated_at_ms: NOW, cloud_threshold_percent: 30, dew_limit_celsius: 2, forecast, reported: null,
      reported_cloud: { state: 'unknown' as const, reason: 'no_report', valid_for_ms: 30_000 },
      forecast_conditions: { state: 'clear' as const, reason: 'cloud_cover_clear', valid_for_ms: 30_000 } });
    mount([{ ...online, weather: weather('a') }, { ...quiet, weather: weather('b') }]);
    // Live marks the forecast without the provider; the credit below the table shows it once.
    const forecasts = await screen.findAllByText(/^10% cloud · clear$/);
    expect(forecasts).toHaveLength(2);
    // The label sits on its own line above the value.
    expect(forecasts[0].previousElementSibling).toHaveTextContent(/^Forecast$/);
    expect(forecasts[0].previousElementSibling).toHaveClass('live-weather-label');
    expect(screen.queryByText(/Open-Meteo · /)).toBeNull();
    const credits = screen.getAllByRole('link', { name: forecast.attribution });
    expect(credits).toHaveLength(1);
    expect(screen.getByTestId('forecast-credits')).toContainElement(credits[0]);
  });

  it('shows what the Sync plugin last did and what N.I.N.A. is doing', async () => {
    const sync = { last_contact_ms: NOW - 60_000, plugin_version: '1.5.0.0', sequence_stale: false, problems: [],
      latest_action: { at_ms: NOW - 180_000, action: 'apply' as const, outcome: 'ok' as const, operation: 'merge', summary: { total_updated: 4 } },
      sequence: { session_id: 's', reported_at_ms: NOW - 1_000, received_at_ms: NOW - 1_000, fresh_for_ms: 45_000, running: true,
        activity: { kind: 'exposing', target_name: 'M 31', exposure_seconds: 300, filter: 'L', completed: 3, total: 30 }, recent: {} } };
    const refused = { at_ms: NOW - 600_000, action: 'apply' as const, outcome: 'refused' as const, operation: 'merge', detail: 'destination changed' };
    mount([{ ...never, sync: { ...sync, latest_action: { at_ms: NOW - 180_000, action: 'image_upload' as const, outcome: 'ok' as const, detail: 'M31_0001.fits' }, problems: [refused] } },
      { ...online, sync: { ...sync, latest_action: null } }, quiet]);
    const plugins = await screen.findAllByTestId('rig-plugins');
    expect(within(plugins[0]).getByText('Sync')).toHaveAttribute('title', 'Contact 1 min ago, plugin 1.5.0.0');
    // A refused merge stays in view after later uploads.
    expect(within(plugins[0]).getByText("Merged N.I.N.A.'s catalog: refused (destination changed)")).toHaveClass('director-error');
    expect(plugins[1]).toHaveTextContent('Director · Sync');
    expect(plugins[2]).toHaveTextContent('Director');
    const sequences = screen.getAllByTestId('sync-sequence');
    // Without its own report, Desert's row shows the Sync plugin's alone.
    expect(sequences[0]).toHaveTextContent(/^Exposing M 31: 300 s L, 3 of 30$/);
    expect(screen.queryByText('No report yet')).toBeNull();
    // Refractor's Director report stays first; the Sync plugin's follows.
    expect(sequences[1]).toHaveTextContent(/^Sync plugin: Exposing M 31/);
    expect(screen.getByText('exposing, Test nebula r1c1, exposure for 3 min, 2 queued')).toBeInTheDocument();
  });

  it('lists the plans once, so a new database gets its rig, then reads the rigs again', async () => {
    let listings = 0;
    let reads = 0;
    server.use(
      http.get('/api/director/v1/plans', () => { listings++; return HttpResponse.json(ok({ warnings: [], rows: [] })); }),
    );
    server.use(http.get('/api/director/v1/rigs/status', () => { reads++; return HttpResponse.json(ok(reads > 1 ? [online] : [])); }));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    render(<QueryClientProvider client={client}><MemoryRouter><DirectorDashboard /></MemoryRouter></QueryClientProvider>);
    expect(await screen.findByText('Small refractor')).toBeInTheDocument();
    expect(listings).toBe(1);
    expect(reads).toBeGreaterThanOrEqual(2);
  });

  it('shows no weather in a word, and only the weather a rig has', async () => {
    const base = { rig_id: 'a', site_id: null, evaluated_at_ms: NOW, cloud_threshold_percent: 30, dew_limit_celsius: null,
      reported_cloud: { state: 'unknown' as const, reason: 'no_report', valid_for_ms: 0 }, forecast_conditions: { state: 'unknown' as const, reason: 'no_forecast', valid_for_ms: 0 } };
    mount([{ ...online, weather: { ...base, reported: null, forecast: null } }]);
    expect(await screen.findByText('No weather')).toBeInTheDocument();
    expect(screen.queryByText(/unavailable/)).toBeNull();
  });

  it("opens a rig's plugin history on click", async () => {
    server.use(http.get('/api/db/refractor/plugin-history', () => HttpResponse.json(ok([
      { at_ms: NOW - 120_000, action: 'image_upload', outcome: 'ok', operation: 'light', detail: 'M31_0002.fits' },
      { at_ms: NOW - 600_000, action: 'apply', outcome: 'refused', operation: 'merge', detail: 'destination changed' },
    ]))));
    mount([online]);
    const button = await screen.findByRole('button', { name: 'History' });
    expect(button).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(button);
    const history = await screen.findByRole('list', { name: 'Plugin history' });
    expect(button).toHaveAttribute('aria-expanded', 'true');
    // Contact times are visible here too, not only in a tooltip.
    expect(screen.getByText(/Program pull 1 h ago \(rev abcdef01\), check-in 2 min ago/)).toBeInTheDocument();
    const items = within(history).getAllByRole('listitem');
    expect(items[0]).toHaveTextContent('2 min ago Uploaded M31_0002.fits');
    expect(items[1]).toHaveClass('director-error');
    fireEvent.click(button);
    expect(screen.queryByRole('list', { name: 'Plugin history' })).toBeNull();
  });

  it('lists what keeps changes from a rig, opens its pairings, and gives when its plugins last pulled', async () => {
    const opened: unknown[] = [];
    const listen = (event: Event) => opened.push((event as CustomEvent).detail);
    window.addEventListener('psf-guard:open-settings', listen);
    server.use(http.get('/api/db/refractor/plugin-history', () => HttpResponse.json(ok([]))));
    const reach: DirectorRigStatusView['reach'] = {
      ...noReach, planning_pulled_ms: NOW - 2 * 86_400_000, merged_ms: NOW - 60_000, changes_waiting: true,
      problems: [{ kind: 'duplicate_pairing', plugin: 'sync', name: 'Observatory PC', clients: [
        { client_id: 'new', paired_at_ms: NOW - 86_400_000, last_contact_ms: NOW - 60_000, version: '1.2.3' },
        { client_id: 'old', paired_at_ms: NOW - 30 * 86_400_000, last_contact_ms: null, version: null },
      ] }],
    };
    try {
      mount([{ ...online, reach }]);
      const problem = await screen.findByTestId('rig-problem');
      expect(problem).toHaveTextContent('The Sync plugin is paired 2 times as Observatory PC. Remove the pairings it no longer uses in Rig setup.');
      expect(problem).toHaveTextContent('last call 1 min ago (1.2.3)');
      expect(problem).toHaveTextContent('no calls');
      expect(screen.getByTestId('changes-waiting')).toHaveTextContent("N.I.N.A. gets the latest plan changes at the Sync plugin's next Pull planning");
      fireEvent.click(within(problem).getByRole('button', { name: 'Open Rig setup' }));
      expect(opened).toEqual([{ intent: 'rigs', databaseId: 'refractor', field: 'plugins' }]);
      fireEvent.click(screen.getByRole('button', { name: 'History' }));
      expect(await screen.findByTestId('rig-reach')).toHaveTextContent('Planning pulled 2 d ago, captures sent 1 min ago');
    } finally {
      window.removeEventListener('psf-guard:open-settings', listen);
    }
  });

  it('keeps reported weather current while the server clock is far behind the browser', async () => {
    const reported = { rig_id: 'a', received_at_ms: NOW - 600_000, sample: { sample_id: 's', profile_id: 'p', source_name: 'Cloud sensor', source_key: 'k', reported_at_ms: NOW - 600_000, connected: true,
      values: { cloud_percent: 85, temperature_celsius: null, dew_point_celsius: null, humidity_percent: null, pressure_hpa: null, rain_mm_per_hour: null, sky_brightness_lux: null, sky_quality_mag_arcsec2: null, sky_temperature_celsius: null, seeing_arcsec: null, wind_direction_degrees: null, wind_speed_m_s: null, wind_gust_m_s: null } } };
    // The server evaluated it ten minutes before this browser's clock.
    const weather = { rig_id: 'a', site_id: null, evaluated_at_ms: NOW - 600_000, cloud_threshold_percent: 30, dew_limit_celsius: null, reported, forecast: null,
      reported_cloud: { state: 'cloudy' as const, reason: 'cloud_cover_above_threshold', valid_for_ms: 30_000 },
      forecast_conditions: { state: 'unknown' as const, reason: 'no_site_forecast', valid_for_ms: 0 } };
    mount([{ ...online, weather }]);
    const observed = await screen.findByText(/^85% cloud · cloudy/);
    expect(observed.closest('div')).toHaveAttribute('title', 'Reported by NINA from Cloud sensor');
  });

  it('shows a disconnected weather source without its last cloud cover', async () => {
    const reported = { rig_id: 'a', received_at_ms: NOW, sample: { sample_id: 's', profile_id: 'p', source_name: 'Cloud sensor', source_key: 'k', reported_at_ms: NOW, connected: false,
      values: { cloud_percent: 5, temperature_celsius: null, dew_point_celsius: null, humidity_percent: null, pressure_hpa: null, rain_mm_per_hour: null, sky_brightness_lux: null, sky_quality_mag_arcsec2: null, sky_temperature_celsius: null, seeing_arcsec: null, wind_direction_degrees: null, wind_speed_m_s: null, wind_gust_m_s: null } } };
    const weather = { rig_id: 'a', site_id: null, evaluated_at_ms: NOW, cloud_threshold_percent: 30, dew_limit_celsius: null, reported, forecast: null,
      reported_cloud: { state: 'unknown' as const, reason: 'weather_source_disconnected', valid_for_ms: 0 },
      forecast_conditions: { state: 'unknown' as const, reason: 'no_site_forecast', valid_for_ms: 0 } };
    mount([{ ...online, weather }]);
    expect(await screen.findByText(/^disconnected/)).toBeInTheDocument();
    expect(screen.queryByText(/5% cloud/)).toBeNull();
  });

  it('says when no rig exists yet', async () => {
    mount([]);
    expect(await screen.findByText(/No rigs yet/)).toBeInTheDocument();
  });

  it('formats ages and reports plainly', () => {
    expect(formatAge(20_000)).toBe('20 s ago');
    expect(formatAge(15 * 60_000)).toBe('15 min ago');
    expect(formatAge(5 * 3_600_000)).toBe('5 h ago');
    expect(formatAge(3 * 86_400_000)).toBe('3 d ago');
    expect(describeNow({ ...never, connectivity: { state: 'online', last_contact_ms: NOW, age_ms: 0 } }, NOW)).toBe('No status report yet');
    expect(describeNow({ ...online, status: { ...online.status!, payload: { state: 'idle', wait_reason: 'clouds', safety: 'unsafe' } } }, NOW)).toBe('idle, waiting: clouds, safety unsafe');
  });

  it('leaves out the reconciliation older Director plugins asked for, which needs nobody', () => {
    const phase = (value: string) => describeNow({ ...online, status: { ...online.status!, payload: { phase: value, target_name: 'Sh2 230' } } }, NOW);
    expect(phase('Stopped; parked; reconciliation required')).toBe('Stopped; parked, Sh2 230');
    expect(phase('Stopped; tracking off; reconciliation required')).toBe('Stopped; tracking off, Sh2 230');
    expect(phase('Stopped; allocation consumed, reconciliation required')).toBe('Stopped, Sh2 230');
    expect(phase('Mount parked.')).toBe('Mount parked, Sh2 230');
  });

  it('freezes stale operation duration and keeps replay history distinct from current status', async () => {
    const row: DirectorRigStatusView = { ...quiet, status: { ...quiet.status!, payload: {
      phase: 'completed', operation: 'Autofocus', operation_elapsed_ms: 120_000, queue_state: 'Deferred',
    } }, recent_operations: [{ received_at_ms: NOW - 1000, event: { schema_version: 1, ledger_id: 'ledger', sequence: 1, contract_version: 1, engine_version: '1',
      assignment_id: 'assignment', assignment_revision: 1, rig_id: 'rig', configuration_id: 'configuration',
      preparation_id: 'prep', event: { kind: 'completed', observation: {
        issued_at_ms: NOW - 3_700_000,
        command: { preparation_id: 'prep', ordinal: 1, goal_id: 'goal', target_id: 'target', recipe_id: 'recipe', operation: { operation: 'before_target' } },
        completion: { preparation_id: 'prep', ordinal: 1, ended_at_ms: NOW - 3_600_000, elapsed_ms: 90000, outcome: { outcome: 'succeeded' } },
      } } } }] };
    expect(describeNow(row, NOW)).toContain('Autofocus for 2 min');
    expect(describeNow(row, NOW + 600_000)).toContain('Autofocus for 2 min');
    mount([row]);
    expect(await screen.findByText('Completed operations (1)')).toBeInTheDocument();
    expect(screen.getByText(/before target: succeeded, 90 s/)).toBeInTheDocument();
    expect(screen.getByText(/completed 1 h ago · received 1 s ago/)).toBeInTheDocument();
  });

  it('expires an explicit lease even when the cached server response was fresh', () => {
    const row = { ...online, status: { ...online.status!, payload: { phase: 'exposing', fresh_for_ms: 45000,
      operation: 'Exposure', operation_elapsed_ms: 10000 } } };
    expect(statusIsStale(row, NOW)).toBe(false);
    expect(statusIsStale(row, NOW + 6000)).toBe(true);
    expect(describeNow(row, NOW + 6000)).toContain('Exposure for 10 s (stale');
  });
});
