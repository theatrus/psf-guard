import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import { ProjectPlanEditor } from '../ProjectSchedulerDialog';

const project = {
  id: 7,
  profile_id: 'profile-1',
  name: 'M31 season',
  description: 'Andromeda data',
  state: 1,
  priority: 2,
  created_at: 1_700_000_000,
  active_at: null,
  inactive_at: null,
  minimum_time: 30,
  minimum_altitude: 25,
  maximum_altitude: 0,
  use_custom_horizon: false,
  horizon_offset: 0,
  meridian_window: 0,
  filter_switch_frequency: 0,
  dither_every: 3,
  enable_grader: true,
  is_mosaic: false,
  exposure_templates: [{
    id: 31,
    profile_id: 'profile-1',
    name: 'Ha template',
    filter_name: 'Ha',
    gain: 100,
    offset: 30,
    bin: 1,
    readout_mode: null,
    twilight_level: 0,
    moon_avoidance_enabled: true,
    moon_avoidance_separation: 60,
    moon_avoidance_width: 7,
    maximum_humidity: 75,
    default_exposure: 300,
    moon_relax_scale: 0,
    moon_relax_max_altitude: 5,
    moon_relax_min_altitude: -15,
    moon_down_enabled: false,
    dither_every: -1,
    minutes_offset: 0,
    plan_count: 1,
  }],
  targets: [{
    id: 11,
    name: 'M31',
    active: true,
    ra_hours: 0.712313,
    dec_degrees: 41.2687,
    epoch_code: 2,
    rotation: 0,
    roi: 100,
    exposure_plans: [{
      id: 21,
      exposure_template_id: 31,
      template_name: 'Ha template',
      filter_name: 'Ha',
      gain: 100,
      offset: 30,
      bin: 1,
      readout_mode: null,
      exposure: 300,
      desired: 40,
      acquired: 12,
      accepted: 10,
      enabled: true,
    }],
  }],
};

function renderDialog(canEdit = true) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  render(
    <QueryClientProvider client={queryClient}>
      <ProjectPlanEditor dbId="db-test" projectId={7} canEdit={canEdit} />
    </QueryClientProvider>
  );
}

describe('ProjectPlanEditor', () => {
  it('shows Target Scheduler coordinates and exposure counts', async () => {
    server.use(
      http.get('/api/db/db-test/projects/7/scheduler', () =>
        HttpResponse.json({ success: true, data: project, error: null, status: 'ready' })
      )
    );
    renderDialog(false);

    expect(await screen.findByText('M31')).toBeInTheDocument();
    expect(screen.getByText(/00h 42m 44\.3s/)).toBeInTheDocument();
    expect(screen.getAllByText('Ha template')).toHaveLength(2);
    expect(screen.getByText('300s')).toBeInTheDocument();
    expect(screen.getByText(/Twilight 0 · humidity 75/)).toBeInTheDocument();
    expect(screen.getByRole('cell', { name: '12' })).toBeInTheDocument();
    expect(screen.getByRole('cell', { name: '10' })).toBeInTheDocument();
    expect(screen.getByText(/View only/)).toBeInTheDocument();
  });

  it('saves smart exposure order with the project settings', async () => {
    let saved: Record<string, unknown> | null = null;
    server.use(
      http.get('/api/db/db-test/projects/7/scheduler', () =>
        HttpResponse.json({ success: true, data: { ...project, flats_handling: 0, smart_exposure_order: false }, error: null, status: 'ready' })
      ),
      http.put('/api/db/db-test/projects/7', async ({ request }) => {
        saved = await request.json() as Record<string, unknown>;
        return HttpResponse.json({ success: true, data: { updated: true }, error: null, status: 'ready' });
      })
    );
    renderDialog();

    const smart = await screen.findByRole('checkbox', { name: 'Smart exposure order' });
    expect(smart).not.toBeChecked();
    await userEvent.click(smart);
    await userEvent.click(screen.getByRole('button', { name: 'Save project' }));

    await waitFor(() => expect(saved).not.toBeNull());
    expect(saved).toMatchObject({ smart_exposure_order: true });
    expect(saved).not.toHaveProperty('flats_handling');
  });

  it("keeps a flats handling value Target Scheduler does not list, and saves a new one in days", async () => {
    const bodies: Array<Record<string, unknown>> = [];
    server.use(
      http.get('/api/db/db-test/projects/7/scheduler', () =>
        HttpResponse.json({ success: true, data: { ...project, flats_handling: 4, smart_exposure_order: false }, error: null, status: 'ready' })
      ),
      http.put('/api/db/db-test/projects/7', async ({ request }) => {
        bodies.push(await request.json() as Record<string, unknown>);
        return HttpResponse.json({ success: true, data: { updated: true }, error: null, status: 'ready' });
      })
    );
    renderDialog();

    const flats = await screen.findByRole('combobox', { name: 'Flats handling' });
    expect(flats).toHaveValue('4');
    expect(within(flats).getByRole('option', { name: 'Within 14 days' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Smart exposure order' }));
    await userEvent.click(screen.getByRole('button', { name: 'Save project' }));
    await waitFor(() => expect(bodies).toHaveLength(1));
    expect(bodies[0]).not.toHaveProperty('flats_handling');

    await userEvent.selectOptions(flats, 'Within 14 days');
    await userEvent.click(screen.getByRole('button', { name: 'Save project' }));
    await waitFor(() => expect(bodies).toHaveLength(2));
    expect(bodies[1]).toMatchObject({ flats_handling: 14 });
  });

  it('creates a plan with template inputs kept separate from counts', async () => {
    let posted: unknown = null;
    server.use(
      http.get('/api/db/db-test/projects/7/scheduler', () =>
        HttpResponse.json({ success: true, data: project, error: null, status: 'ready' })
      ),
      http.post('/api/db/db-test/targets/11/exposure-plans', async ({ request }) => {
        posted = await request.json();
        return HttpResponse.json({
          success: true,
          data: { ...project.targets[0].exposure_plans[0], id: 22, filter_name: 'OIII' },
          error: null,
          status: 'ready',
        });
      })
    );
    const user = userEvent.setup();
    renderDialog();

    await screen.findByText('M31');
    await user.click(screen.getByRole('button', { name: 'Add plan' }));
    await user.type(screen.getByLabelText('Filter'), 'OIII');
    await user.click(screen.getByRole('button', { name: 'Create plan' }));

    await waitFor(() => expect(posted).not.toBeNull());
    expect(posted).toMatchObject({
      filter_name: 'OIII',
      exposure: 60,
      desired: 1,
      bin: 1,
      enabled: true,
    });
  });

  it('reuses an exposed profile template by id', async () => {
    let posted: unknown = null;
    server.use(
      http.get('/api/db/db-test/projects/7/scheduler', () =>
        HttpResponse.json({ success: true, data: project, error: null, status: 'ready' })
      ),
      http.post('/api/db/db-test/targets/11/exposure-plans', async ({ request }) => {
        posted = await request.json();
        return HttpResponse.json({
          success: true,
          data: { ...project.targets[0].exposure_plans[0], id: 22 },
          error: null,
          status: 'ready',
        });
      })
    );
    const user = userEvent.setup();
    renderDialog();

    await screen.findByText('M31');
    await user.click(screen.getByRole('button', { name: 'Add plan' }));
    await user.selectOptions(screen.getByLabelText('Exposure template'), '31');
    expect(screen.queryByLabelText('Filter')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Gain')).not.toBeInTheDocument();
    expect(screen.getByText(/Gain 100 · Offset 30 · 1×1/)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Create plan' }));

    await waitFor(() => expect(posted).not.toBeNull());
    expect(posted).toMatchObject({
      exposure_template_id: 31,
      filter_name: 'Ha',
      gain: 100,
      offset: 30,
      bin: 1,
    });
  });
});
