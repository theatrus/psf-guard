import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import { visibilityRig } from '../visibilityRig';
import VisibilityPanel from '../VisibilityPanel';
import { formatHours } from '../visibilityFormat';
import type { DirectorFeasibility, DirectorRigFeasibility } from '../../../api/types';

const ok = (data: unknown) => HttpResponse.json({ success: true, data, error: null });
const noon = Date.UTC(2026, 8, 25, 19, 53);
function rig(name: string, id: string, hoursUp: number, custom: boolean, inPlan: boolean): DirectorRigFeasibility {
  const samples = [];
  for (let i = 0; i < 288; i++) {
    const t = noon + i * 300_000;
    const hour = i / 12;
    const sun = 40 * Math.cos(((hour - 12) / 24) * 2 * Math.PI) * -1;
    samples.push({ t_ms: t, sun_altitude_degrees: sun, moon_altitude_degrees: 30 * Math.sin((hour / 24) * 2 * Math.PI),
      targets: [{ altitude_degrees: 20 + 50 * Math.max(0, Math.sin(((hour - 4) / 20) * Math.PI)), azimuth_degrees: (hour * 15) % 360, horizon_altitude_degrees: custom ? 10 + 30 * (i % 2) : null, allowed: hoursUp > 0, meridian_blocked: custom && hour > 13 && hour < 14.5 }] });
  }
  const night = { date: '2026-09-25', noon_ms: noon, dusk_ms: noon + 7 * 3_600_000, dawn_ms: noon + 17 * 3_600_000, dark_hours: 10, available_dark_hours: 10, moon_illumination: 0.96, moon_hours_up_in_dark: 6,
    targets: [{ id: 'center', hours_up: hoursUp, hours_up_available: hoursUp, hours_up_moon_down: hoursUp / 2, hours_lost_to_meridian: custom ? 1.5 : 0, transit_ms: custom ? noon + 14 * 3_600_000 : null, max_altitude_degrees: hoursUp > 0 ? 71 : -5, min_moon_separation_degrees: 34 }] };
  // The second night the site's forecast clears only until midnight.
  const cloudy = { ...night, date: '2026-09-26', moon_illumination: 0.9, available_dark_hours: 4, targets: [{ ...night.targets[0], hours_up_available: Math.min(hoursUp, 2) }] };
  const forecastMark = { scope: 'site' as const, state: 'limited' as const, windows: [], note: '', source: { kind: 'forecast' as const, provider: 'open_meteo' as const, fetched_at_ms: noon } };
  return { rig: { id, name, revision: 1 }, catalog_name: name, site: { latitude_degrees: 34.2, longitude_degrees: -118.3, elevation_meters: 400 }, custom_horizon: custom,
    center: { ra_degrees: 10.68, dec_degrees: 41.27 },
    limits: { minimum_altitude_degrees: 25, maximum_altitude_degrees: 90, meridian_exclusion: { before_ms: 0, after_ms: 0 }, horizon_offset_degrees: 0, meridian_window_minutes: 0 },
    nights: [night, cloudy], availability: [{ state: 'available', windows: [], marks: [] }, { state: 'limited', windows: [], marks: [forecastMark] }],
    curve: { night, samples }, hours_needed: inPlan ? 12 : null, nights_to_complete: inPlan && hoursUp > 0 ? 3 : null, in_plan: inPlan };
}
const scheduled = {
  rig_id: 'a', catalog_name: 'RedCat 61', runtime: 'target_scheduler', outcome: { kind: 'scheduled', completes_on: '2026-09-27', unscheduled: 0 },
  dates: ['2026-09-25', '2026-09-26', '2026-09-27'], planned: [0, 72, 72], others: [{ name: 'Soul Nebula', hours: 9.6 }], notes: [],
};
const moonlight = {
  rig: { id: 'a', name: 'RedCat 61', revision: 1 }, start_ms: noon, step_ms: 300_000,
  filters: [
    { filter_name: 'Ha', exposure_seconds: 300, frames: 400, moonlit_frames: 120, response: { moonlight: 0.3, sky: 0.5 }, basis: { kind: 'measured' },
      penalties: Array.from({ length: 289 }, (_, i) => i < 84 || i > 204 ? null : i < 144 ? 1 : 1.6) },
    { filter_name: 'SII', exposure_seconds: 0, frames: 0, moonlit_frames: 0, response: null, basis: null, penalties: Array.from({ length: 289 }, () => null) },
  ],
};
function mount(view: DirectorFeasibility, compact = false, rigCenters?: Record<string, { ra_degrees: number; dec_degrees: number }>, projected: unknown = scheduled) {
  const bodies: unknown[] = [];
  server.use(
    http.post('/api/director/v1/projects/project/feasibility', async ({ request }) => { bodies.push(await request.json()); return ok(view); }),
    http.post('/api/director/v1/rigs/:rig/moonlight', ({ params }) => ok(params.rig === 'a' ? moonlight : { ...moonlight, filters: [] })),
    http.post('/api/director/v1/projects/project/projection', () => ok({ nights: 14, warnings: [], rigs: [projected] })),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(<QueryClientProvider client={client}><VisibilityPanel projectId="project" center={{ ra_degrees: 38.2, dec_degrees: 61.45 }} rigCenters={rigCenters} compact={compact} /></QueryClientProvider>);
  return bodies;
}

describe('visibility panel', () => {
  it('says how long the target is visible tonight, draws the chart, and estimates the nights owed', async () => {
    const bodies = mount({ center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [],
      rigs: [rig('RedCat 61', 'a', 6.2, true, true), rig('C925 data', 'b', 0, false, false)] });
    expect(await screen.findByTestId('visibility-verdict')).toHaveTextContent('Visible 6.2 h tonight from RedCat 61 (10.0 h dark, peak 71°, 1.5 h lost to the meridian pause). Moon 96% lit, 34° away, up 6.0 h.');
    expect(document.querySelector('.visibility-chart .paused')?.getAttribute('d')).toMatch(/^M/);
    expect(document.querySelector('.visibility-chart .transit')).toBeInTheDocument();
    expect(bodies[0]).toEqual({ center: { ra_degrees: 38.2, dec_degrees: 61.45 } });
    expect(screen.getByRole('img', { name: 'Altitude of the target tonight at RedCat 61' })).toBeInTheDocument();
    expect(document.querySelector('.visibility-chart .target')?.getAttribute('d')).toMatch(/^M/);
    expect(document.querySelector('.visibility-chart .horizon')?.getAttribute('d')).toMatch(/^M/);
    expect(document.querySelectorAll('.visibility-chart .band-dark, .visibility-chart .band-deep').length).toBeGreaterThan(0);
    expect(screen.getByText(/custom horizon and limit/)).toBeInTheDocument();
    expect(screen.getByTestId('visibility-estimate')).toHaveTextContent("12.0 h left on this rig: about 3 nights at the target's clear hours this week.");
    // The rig's own schedule ranks the plan against its other work.
    expect(await screen.findByText(/^Done by .+ on this rig's Target Scheduler schedule\. Before then, the rig also shoots Soul Nebula \(9\.6 h\)\.$/)).toBeInTheDocument();
    const nights = within(screen.getByRole('columnheader', { name: 'Night' }).closest('table')!);
    expect(nights.getAllByRole('row')).toHaveLength(3);
    // The nights show the clear hours and what set them.
    expect(nights.getAllByRole('row')[2]).toHaveTextContent(/2\.0 h.*Forecast \(Open-Meteo, fetched .+\): Limited/);
    fireEvent.change(screen.getByLabelText('Visibility rig'), { target: { value: 'b' } });
    expect(await screen.findByTestId('visibility-verdict')).toHaveTextContent('Not visible tonight from C925 data: never above 25° while dark.');
    expect(screen.getByText(/minimum altitude 25°/)).toBeInTheDocument();
    expect(screen.queryByTestId('visibility-estimate')).not.toBeInTheDocument();
  });

  it('shows what moonlight costs each narrowband filter tonight', async () => {
    mount({ center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [],
      rigs: [rig('RedCat 61', 'a', 6.2, false, true), rig('C925 data', 'b', 6, false, false)] });
    expect(await screen.findByTestId('moonlight-words')).toHaveTextContent('Moonlight tonight. Ha: 1.0× to 1.6×; SII: not enough scanned frames to tell.');
    const strip = screen.getByRole('img', { name: "Exposure needed in tonight's moonlight at RedCat 61" });
    expect(strip.querySelectorAll('.cost').length).toBe(121);
    expect(screen.getByRole('columnheader', { name: 'Ha' })).toBeInTheDocument();
    expect(screen.getAllByRole('cell', { name: '1.6×' }).length).toBeGreaterThan(3);
    // A rig with no narrowband filter shows nothing.
    fireEvent.change(screen.getByLabelText('Visibility rig'), { target: { value: 'b' } });
    await waitFor(() => expect(screen.queryByTestId('moonlight-words')).not.toBeInTheDocument());
  });

  it('folds the nights table away under the framing stage and keeps the verdict, chart and estimate', async () => {
    mount({ center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [], rigs: [rig('RedCat 61', 'a', 6.2, true, true)] }, true);
    expect(await screen.findByTestId('visibility-verdict')).toHaveTextContent('Visible 6.2 h tonight');
    expect(document.querySelector('.visibility.is-compact')).toBeInTheDocument();
    expect(screen.getByRole('img', { name: 'Altitude of the target tonight at RedCat 61' }).getAttribute('viewBox')).toBe('0 0 720 132');
    expect(screen.getByTestId('visibility-estimate')).toBeInTheDocument();
    const more = document.querySelector('details.visibility-more')!;
    expect(more).not.toHaveAttribute('open');
    expect(more.querySelector('summary')).toHaveTextContent('Legend and the next 2 nights');
    expect(more.querySelector('.visibility-legend')).toBeInTheDocument();
    expect(more.querySelectorAll('tbody tr')).toHaveLength(2);
  });

  it('shows the server warnings when no rig has a site', async () => {
    mount({ center: { ra_degrees: 1, dec_degrees: 1 }, target_name: 'Target', nights: 7, rigs: [], warnings: ['No rig has a location yet.'] });
    expect(await screen.findByText('No rig has a location yet.')).toBeInTheDocument();
    expect(formatHours(0)).toBe('none');
    expect(formatHours(0.5)).toBe('30 min');
  });

  it('times a separately framed rig where the view has it, and names the plan limits it used', async () => {
    const timed = rig('RedCat 61', 'a', 6.2, true, true);
    timed.limits = { ...timed.limits, horizon_offset_degrees: 2, meridian_window_minutes: 60 };
    const bodies = mount({ center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [], rigs: [timed] },
      false, { a: { ra_degrees: 40.12345, dec_degrees: 60.5 } });
    expect(await screen.findByText(/custom horizon \+2° and limit · within 60 min of the meridian/)).toBeInTheDocument();
    expect(bodies[0]).toEqual({ center: { ra_degrees: 38.2, dec_degrees: 61.45 }, rig_centers: { a: { ra_degrees: 40.123, dec_degrees: 60.5 } } });
  });

  it('says why a rig has no projection, and when it is done', async () => {
    const view = { center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [], rigs: [rig('RedCat 61', 'a', 6.2, true, true)] };
    mount(view, false, undefined, { ...scheduled, runtime: null, outcome: { kind: 'skipped', reason: 'The plan\'s project is not active in the rig\'s database. Set it active in Target Scheduler to schedule it.' }, notes: ['The rig\'s database could not be read.'] });
    expect(await screen.findByText(/^No projection for this rig: The plan's project is not active/)).toBeInTheDocument();
    expect(screen.getByTestId('visibility-projection')).toHaveTextContent("The rig's database could not be read.");
  });

  it('says when the rig already has every frame', async () => {
    const view = { center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [], rigs: [rig('RedCat 61', 'a', 6.2, true, true)] };
    mount(view, false, undefined, { ...scheduled, outcome: { kind: 'done' } });
    expect(await screen.findByText('This rig has taken every frame.')).toBeInTheDocument();
  });

  it('tells what follows it which rig it shows, by the rule it chooses its own rig with', async () => {
    const shown: unknown[] = [];
    const view = { center: { ra_degrees: 38.2, dec_degrees: 61.45 }, target_name: 'IC 1805', nights: 7, warnings: [],
      rigs: [rig('C925 data', 'b', 0, false, false), rig('RedCat 61', 'a', 6.2, true, true)] } as DirectorFeasibility;
    server.use(
      http.post('/api/director/v1/projects/project/feasibility', () => ok(view)),
      http.post('/api/director/v1/projects/project/projection', () => ok({ nights: 14, warnings: [], rigs: [scheduled] })),
    );
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    const onRig = (rig: unknown) => { shown.push(rig); };
    render(<QueryClientProvider client={client}><VisibilityPanel projectId="project" center={{ ra_degrees: 38.2, dec_degrees: 61.45 }} compact onRig={onRig} /></QueryClientProvider>);
    // Still timing the target: no rig is named, so nothing is measured for a guess.
    expect(shown).toEqual([{ state: 'loading' }]);
    // The first rig timed, whichever the plan lists first.
    const select = await screen.findByLabelText('Visibility rig');
    expect(shown.at(-1)).toEqual({ state: 'ready', rigId: view.rigs[0].rig.id });
    fireEvent.change(select, { target: { value: view.rigs[1].rig.id } });
    expect(shown.at(-1)).toEqual({ state: 'ready', rigId: view.rigs[1].rig.id });
    // The rule itself.
    expect(visibilityRig(view.rigs, null)).toBe(view.rigs[0]);
    expect(visibilityRig(view.rigs, view.rigs[1].rig.id)).toBe(view.rigs[1]);
    expect(visibilityRig(view.rigs, 'gone')).toBe(view.rigs[0]);
    expect(visibilityRig([], null)).toBeUndefined();
    expect(visibilityRig(undefined, null)).toBeUndefined();
  });
});
