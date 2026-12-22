import { Profiler, type ReactNode } from 'react';
import { focusManager, QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { server } from '../../../test/msw-server';
import { AccessContext, useAccess } from '../../../auth/access';
import RigProfileCard from '../RigProfileCard';
import type { DirectorRigProfile, DirectorRigProfileEdit, DirectorRigProfileView } from '../../../api/types';
import { editFromForm, formFromProfile } from '../rigProfileForm';
import { unsavedLabels } from '../../../hooks/useUnsavedChanges';

const ok = (data: unknown) => ({ success: true, data, error: null });
const rig = { id: '22222222-2222-4222-8222-222222222222', name: 'RedCat', revision: 1 };
beforeEach(() => {
  server.use(
    http.get(`/api/director/v1/rigs/${rig.id}/collaboration`, () => HttpResponse.json(ok([]))),
    http.get('/api/director/v1/preferences', () => HttpResponse.json(ok({ global_id: 'g', presets: {}, sites: [] }))),
    http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok({ scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null }))),
    http.get('/api/director/v1/rigs/profiles', () => HttpResponse.json(ok([]))),
    http.get('/api/director/v1/preferences/global/g', () => HttpResponse.json(ok({ scope: 'global', scope_id: 'g', revision: 1, overrides: { weights: {} }, enabled: null, site_id: null, scheduling: {} }))),
    http.get(`/api/director/v1/rigs/${rig.id}/scheduling`, () => HttpResponse.json(ok(compared([])))),
  );
});
const compared = (projects: Array<{ name: string; state: number; plan: { id: string; name: string; revision: number } | null; changes: Array<{ label: string; was: string; now: string }> }>) => ({
  rig, catalog_slug: 'catalog', catalog_name: 'RedCat 61', projects, matching: 1, unset: ['horizon offset'], digest: projects.length ? 'a'.repeat(64) : 'b'.repeat(64), applied: false, push: null, warnings: [],
});
const optics = { sensor_width_px: 6248, sensor_height_px: 4176, pixel_size_um: 3.76, focal_length_mm: 250, aperture_mm: 51, rotation: { mode: 'manual' as const, angle_degrees: 0 } };
const site = { latitude_degrees: 34.2, longitude_degrees: -118.3, elevation_meters: 400 };
const empty: DirectorRigProfile = {
  rig_id: rig.id, revision: 0, optics: null, site: null, horizon: null, sky_quality: null,
  limits: { value: { minimum_altitude_degrees: 20, maximum_altitude_degrees: 90, meridian_exclusion: { before_ms: 0, after_ms: 0 } }, source: { kind: 'manual' }, reported_at_ms: 1 },
  configuration: null, peer_id: null, updated_at_ms: 1,
};
function fixture(conflictOnce = false) {
  const saves: DirectorRigProfileEdit[] = [];
  let profile = empty;
  const view = (): DirectorRigProfileView => ({
    rig, profile, field_of_view: null,
    defaults: {
      optics: { value: optics, source: { kind: 'frame_headers', file_name: 'newest.fits' }, reported_at_ms: 2 },
      site: { value: site, source: { kind: 'frame_headers', file_name: 'newest.fits' }, reported_at_ms: 2 },
      field_of_view: null,
      filters: ['Ha', 'OIII'],
    },
    mode: { set: profile.mode ?? null, runtime: profile.mode ?? 'target_scheduler', paired: false, equipment: false },
    filter_list: null,
  });
  server.use(
    http.get('/api/peers', () => HttpResponse.json(ok([{ id: 'obs', name: 'Observatory', base_url: 'https://obs.example', catalog_id: null, token_configured: true }]))),
    http.get('/api/director/v1/catalogs/catalog/rig/profile', () => HttpResponse.json(ok(view()))),
    http.put('/api/director/v1/catalogs/catalog/rig/profile', async ({ request }) => {
      const edit = await request.json() as DirectorRigProfileEdit;
      saves.push(edit);
      if (conflictOnce && saves.length === 1) return HttpResponse.json({ success: false, data: null, error: 'stale' }, { status: 409 });
      profile = { ...profile, revision: profile.revision + 1,
        optics: edit.optics ? { ...edit.optics, reported_at_ms: 3 } : null,
        site: edit.site ? { ...edit.site, reported_at_ms: 3 } : null,
        sky_quality: edit.sky_quality ? { ...edit.sky_quality, reported_at_ms: 3 } : null,
        limits: { ...edit.limits, reported_at_ms: 3 }, peer_id: edit.peer_id,
        // The server leaves a cleared mode or filter list out of the profile.
        ...(edit.mode != null ? { mode: edit.mode } : {}),
        ...(edit.filters != null ? { filters: { ...edit.filters, reported_at_ms: 3 } } : {}) };
      return HttpResponse.json(ok({ ...view(), profile, field_of_view: { width_degrees: 5.38, height_degrees: 3.6, pixel_scale_arcsec: 3.1, focal_ratio: 4.9 } }));
    }),
  );
  return { saves };
}
function mount(canWrite = true, client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } }), onRender?: () => void, card = <RigProfileCard slug="catalog" />) {
  function Wrapper({ children }: { children: ReactNode }) {
    const access = useAccess();
    return <QueryClientProvider client={client}><AccessContext.Provider value={{ ...access, canWrite }}>{children}</AccessContext.Provider></QueryClientProvider>;
  }
  return render(onRender ? <Profiler id="rig-profile" onRender={onRender}>{card}</Profiler> : card, { wrapper: Wrapper });
}

describe('Rig profile card', () => {
  it('shows the Sync plugin beside the Director plugin on the Plugins tab', async () => {
    fixture();
    server.use(
      http.get('/api/director/v1/catalogs/catalog/rig/plugin', () => HttpResponse.json(ok({
        coordinator_instance_id: '44444444-4444-4444-8444-444444444444', catalog_id: '33333333-3333-4333-8333-333333333333', rig_id: rig.id,
        profile_revision: 4, configuration: null, filter_names: {}, camera_defaults: null,
        clients: [], plans: [], policy: null, work: 'not_allowed', left_out: [], grant: null, last_contact_at_ms: null,
      }))),
      http.get('/api/databases', () => HttpResponse.json(ok([{ id: 'catalog', name: 'RedCat 61' }]))),
    );
    mount(true, undefined, undefined, <RigProfileCard slug="catalog" initialTab="director" syncPlugin={<section aria-label="PSF Guard Sync">Pair the Sync plugin</section>} />);

    expect(await screen.findByRole('tab', { name: 'Plugins' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('region', { name: 'PSF Guard Sync' })).toBeVisible();
    expect(screen.getByRole('group', { name: 'Plugins on this rig' })).toBeVisible();
    expect(await screen.findByRole('heading', { name: 'PSF Guard Director' })).toBeVisible();
    fireEvent.click(screen.getByRole('tab', { name: 'Optics' }));
    expect(screen.queryByRole('region', { name: 'PSF Guard Sync' })).not.toBeInTheDocument();
  });

  it('still offers the Sync plugin when the rig profile cannot load', async () => {
    let listed = 0;
    server.use(
      http.get('/api/director/v1/catalogs/catalog/rig/profile', () => HttpResponse.json({ success: false, data: null, error: 'No rig yet' }, { status: 404 })),
      http.get('/api/director/v1/plans', () => { listed += 1; return HttpResponse.json(ok({ rows: [], warnings: [] })); }),
    );
    mount(true, undefined, undefined, <RigProfileCard slug="catalog" syncPlugin={<section aria-label="PSF Guard Sync">Pair the Sync plugin</section>} />);

    expect(await screen.findByRole('region', { name: 'PSF Guard Sync' })).toBeVisible();
    await waitFor(() => expect(listed).toBe(1));
    // The rig is missing, not broken: no error beside the Sync plugin.
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('lists the plans once to create the rig of a database added since the last listing', async () => {
    fixture();
    let listed = 0;
    let lookups = 0;
    let summaries = 0;
    server.use(
      http.get('/api/director/v1/rigs/profiles', () => { summaries += 1; return HttpResponse.json(ok([])); }),
      http.get('/api/director/v1/plans', () => { listed += 1; return HttpResponse.json(ok({ rows: [], warnings: [] })); }),
      http.get('/api/director/v1/catalogs/catalog/rig/profile', () => {
        lookups += 1;
        if (listed === 0) return HttpResponse.json({ success: false, data: null, error: 'No rig yet' }, { status: 404 });
        return undefined;
      }),
    );
    mount();

    expect(await screen.findByRole('tab', { name: 'Optics' })).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(listed).toBe(1);
    expect(lookups).toBe(2);
    // The rig list reads the summaries again, so its header shows the new rig.
    await waitFor(() => expect(summaries).toBeGreaterThan(1));
  });

  it('uses vertical keyboard navigation on the setup rail and horizontal navigation on narrow screens', async () => {
    let wide = true;
    let onChange = () => {};
    const remove = vi.fn();
    vi.stubGlobal('matchMedia', vi.fn(() => ({
      get matches() { return wide; },
      addEventListener: (_event: string, listener: () => void) => { onChange = listener; },
      removeEventListener: remove,
    })));
    let unmount = () => {};
    try {
      fixture(); ({ unmount } = mount());
      const opticsTab = await screen.findByRole('tab', { name: 'Optics' });
      const nav = screen.getByRole('tablist', { name: 'Rig setup sections' });
      expect(nav).toHaveAttribute('aria-orientation', 'vertical');
      opticsTab.focus();
      fireEvent.keyDown(opticsTab, { key: 'ArrowDown' });
      expect(screen.getByRole('tab', { name: 'Site' })).toHaveFocus();
      wide = false;
      act(() => onChange());
      expect(nav).toHaveAttribute('aria-orientation', 'horizontal');
      fireEvent.keyDown(screen.getByRole('tab', { name: 'Site' }), { key: 'ArrowRight' });
      expect(screen.getByRole('tab', { name: 'Limits and delivery' })).toHaveFocus();
    } finally { unmount(); vi.unstubAllGlobals(); }
    expect(remove).toHaveBeenCalledWith('change', onChange);
  });

  it('keeps edits across focused tabs and supports keyboard navigation', async () => {
    fixture(); mount();
    const opticsTab = await screen.findByRole('tab', { name: 'Optics' });
    fireEvent.change(screen.getByLabelText('Focal length'), { target: { value: '310' } });
    expect(screen.getByRole('tabpanel', { name: 'Optics' })).toBeVisible();
    expect(screen.queryByRole('tabpanel', { name: 'Site' })).not.toBeInTheDocument();
    opticsTab.focus();
    fireEvent.keyDown(opticsTab, { key: 'ArrowRight' });
    expect(screen.getByRole('tab', { name: 'Site' })).toHaveFocus();
    expect(screen.getByRole('tabpanel', { name: 'Site' })).toBeVisible();
    fireEvent.click(opticsTab);
    expect(screen.getByLabelText('Focal length')).toHaveValue(310);
    fireEvent.keyDown(opticsTab, { key: 'End' });
    expect(screen.getByRole('tab', { name: 'Collaboration' })).toHaveFocus();
    expect(await screen.findByRole('button', { name: 'Connect server' })).toBeVisible();
    expect(within(screen.getByRole('region', { name: 'Collaboration' })).getByText('Early beta')).toHaveAttribute('title', 'Collaboration through a shared server is an early beta.');
    expect(screen.queryByRole('button', { name: 'Save rig profile' })).not.toBeInTheDocument();
  });
  it('fills optics and site from frame headers, previews the field, and saves with the read revision', async () => {
    const { saves } = fixture(); mount();
    expect(await screen.findAllByText('Not set', { selector: '.rig-profile-source' })).toHaveLength(2);
    // Only the Director plugin reports camera modes, and it is an early beta.
    expect(screen.getByText(/only the N\.I\.N\.A\. Director plugin reports them/)).toBeInTheDocument();
    expect(screen.getByText('Early beta')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Use frame headers (newest.fits)' }));
    expect(screen.getByLabelText('Sensor width')).toHaveValue(6248);
    expect(screen.getByTestId('rig-profile-fov')).toHaveTextContent('Field 5.38° × 3.60°, 3.10″ per pixel, f/4.9');
    expect(screen.getAllByText(/^From frame headers of newest\.fits/)[0]).toBeInTheDocument();
    fireEvent.click(screen.getByRole('tab', { name: 'Site' }));
    fireEvent.click(screen.getByRole('button', { name: 'Use frame headers' }));
    expect(screen.getByLabelText('Latitude')).toHaveValue(34.2);
    // Not sent yet: the card says so, and Settings would ask before closing.
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    expect(unsavedLabels()).toEqual([expect.stringMatching(/ setup$/)]);
    fireEvent.change(screen.getByLabelText('Bortle class'), { target: { value: '6' } });
    fireEvent.click(screen.getByRole('tab', { name: 'Limits and delivery' }));
    fireEvent.change(screen.getByLabelText('Stop before meridian'), { target: { value: '10' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByText('Saved rig profile revision 1.')).toBeInTheDocument();
    expect(saves).toHaveLength(1);
    await waitFor(() => expect(screen.queryByText('Unsaved changes')).not.toBeInTheDocument());
    expect(unsavedLabels()).toEqual([]);
    expect(saves[0].expected_revision).toBe(0);
    expect(saves[0].optics).toEqual({ value: optics, source: { kind: 'frame_headers', file_name: 'newest.fits' } });
    expect(saves[0].site?.value).toEqual(site);
    expect(saves[0].sky_quality?.value).toEqual({ bortle_class: 6, sqm_mag_per_arcsec2: null });
    expect(saves[0].limits.value.meridian_exclusion).toEqual({ before_ms: 600000, after_ms: 0 });
    // A hand edit after a header fill changes the source, and the next save uses the new revision.
    fireEvent.click(screen.getByRole('tab', { name: 'Optics' }));
    fireEvent.change(screen.getByLabelText('Focal length'), { target: { value: '260' } });
    expect(screen.getAllByText(/^Set by hand/)[0]).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1].expected_revision).toBe(1);
    expect(saves[1].optics?.source).toEqual({ kind: 'manual' });
    expect(saves[1].optics?.value.focal_length_mm).toBe(260);
  });

  it('refuses a half-filled form before sending and stops after a lost race', async () => {
    fixture(true); mount();
    await screen.findByRole('button', { name: 'Save rig profile' });
    fireEvent.change(screen.getByLabelText('Focal length'), { target: { value: '250' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('sensor size, pixel size and focal length together');
    fireEvent.change(screen.getByLabelText('Focal length'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('This rig changed since you loaded it');
    expect(screen.getByRole('button', { name: 'Save rig profile' })).toBeDisabled();
  });

  it('names a registered peer the plans push to, and keeps an unregistered one visible', async () => {
    const { saves } = fixture(); mount();
    fireEvent.click(await screen.findByRole('tab', { name: 'Limits and delivery' }));
    const select = await screen.findByLabelText('Send plans to');
    await waitFor(() => expect(screen.getByRole('option', { name: 'Observatory' })).toBeInTheDocument());
    expect(select).toHaveValue('');
    fireEvent.change(select, { target: { value: 'obs' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByText('Saved rig profile revision 1.')).toBeInTheDocument();
    expect(saves[0].peer_id).toBe('obs');
    expect(saves[0].limits.value.minimum_altitude_degrees).toBe(20);
    fireEvent.change(select, { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1].peer_id).toBeNull();
    // A peer the registry no longer has still shows on the form, so the operator sees what will not happen.
    const gone = formFromProfile({ ...empty, peer_id: 'old-site' });
    expect(gone.peerId).toBe('old-site');
    expect((editFromForm(gone, empty) as DirectorRigProfileEdit).peer_id).toBe('old-site');
  });

  it("saves a typed filter list, offers the database's filters, and clears an empty list", async () => {
    const { saves } = fixture(); mount();
    const names = await screen.findByLabelText('Filter names');
    expect(screen.getByText(/Type one name per line, as N\.I\.N\.A\. spells it\. Planning warns when a template uses a filter that isn't on this list\./)).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: "Use this database's filters (Ha, OIII)" }));
    expect(names).toHaveValue('Ha\nOIII');
    // Once the field matches, the offer goes away.
    expect(screen.queryByRole('button', { name: /Use this database's filters/ })).not.toBeInTheDocument();
    // One per line, so a name with a comma survives.
    fireEvent.change(names, { target: { value: ' L\nHa 7nm, Astrodon\n\nha 7NM, astrodon\nOIII ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByText('Saved rig profile revision 1.')).toBeInTheDocument();
    expect(saves[0].filters).toEqual({ value: ['L', 'Ha 7nm, Astrodon', 'OIII'], source: { kind: 'manual' } });
    expect(await screen.findByLabelText('Filter names')).toHaveValue('L\nHa 7nm, Astrodon\nOIII');

    // The server counts bytes: 22 three-byte characters are too long.
    fireEvent.change(screen.getByLabelText('Filter names'), { target: { value: 'L\n' + '€'.repeat(22) } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByText(/is too long\. Use at most 64 bytes\./)).toBeInTheDocument();
    expect(saves).toHaveLength(1);

    fireEvent.change(screen.getByLabelText('Filter names'), { target: { value: ' \n ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(saves).toHaveLength(2));
    expect(saves[1].filters).toBeNull();
  });

  it('shows values read only without a save button', async () => {
    fixture(); mount(false);
    expect(await screen.findByText('Read only')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Save rig profile' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Use frame headers/ })).not.toBeInTheDocument();
  });

  it('keeps an existing horizon and reported source when the form resaves', () => {
    const profile: DirectorRigProfile = { ...empty, revision: 3,
      optics: { value: optics, source: { kind: 'plugin' }, reported_at_ms: 5 },
      horizon: { value: { mode: 'custom', points: [{ azimuth_degrees: 0, altitude_degrees: 12 }] }, source: { kind: 'plugin' }, reported_at_ms: 5 } };
    const edit = editFromForm(formFromProfile(profile), profile);
    expect(typeof edit).not.toBe('string');
    if (typeof edit === 'string') return;
    expect(edit.expected_revision).toBe(3);
    expect(edit.optics?.source).toEqual({ kind: 'plugin' });
    expect(edit.horizon?.value).toEqual({ mode: 'custom', points: [{ azimuth_degrees: 0, altitude_degrees: 12 }] });
  });

  it('takes its site from the planning site, and pastes a horizon of its own that wins', async () => {
    const { saves } = fixture();
    const settingsSaves: unknown[] = [];
    const backyard = { id: '33333333-3333-4333-8333-333333333333', name: 'Backyard', revision: 1 };
    const curve = { mode: 'custom' as const, points: [{ azimuth_degrees: 0, altitude_degrees: 15 }, { azimuth_degrees: 90, altitude_degrees: 25 }, { azimuth_degrees: 360, altitude_degrees: 15 }] };
    let rigSettings = { scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null as string | null };
    server.use(
      http.get('/api/director/v1/preferences', () => HttpResponse.json(ok({ global_id: 'g', presets: {}, sites: [backyard] }))),
      http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok(rigSettings))),
      http.put(`/api/director/v1/preferences/rig/${rig.id}`, async ({ request }) => {
        const body = await request.json() as typeof rigSettings;
        settingsSaves.push(body);
        rigSettings = { ...body, revision: body.revision + 1 };
        return HttpResponse.json(ok(rigSettings));
      }),
      http.get('/api/director/v1/rigs/profiles', () => HttpResponse.json(ok([{ rig, catalog_slug: 'catalog', catalog_name: 'RedCat 61', profile: empty, field_of_view: null, default_exposure_seconds: { broadband: 120, narrowband: 300 },
        site: { site: rigSettings.site_id ? backyard : null, location: rigSettings.site_id ? site : null, location_from: rigSettings.site_id ? 'site' : 'none', horizon: { mode: 'fixed_minimum' }, horizon_from: 'none' } }]))),
      http.post('/api/director/v1/horizons/parse', async ({ request }) => {
        const { text } = await request.json() as { text: string };
        return text.includes('north')
          ? HttpResponse.json({ success: false, data: null, error: 'Horizon file not read: line 1 is not an azimuth and an altitude.' }, { status: 400 })
          : HttpResponse.json(ok(curve));
      }),
    );
    mount();
    expect(await screen.findByTestId('rig-site-origin')).toHaveTextContent('Planning uses no location yet and a flat horizon at the minimum altitude.');
    fireEvent.click(await screen.findByRole('tab', { name: 'Site' }));
    fireEvent.change(await screen.findByLabelText('Planning site'), { target: { value: backyard.id } });

    fireEvent.change(screen.getByLabelText('Rig horizon file text'), { target: { value: 'north 5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Use pasted horizon' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('line 1 is not an azimuth');
    fireEvent.change(screen.getByLabelText('Rig horizon file text'), { target: { value: '90 25\n' } });
    fireEvent.click(screen.getByRole('button', { name: 'Use pasted horizon' }));
    await waitFor(() => expect(screen.getByTestId('horizon-summary')).toHaveTextContent('3 points, highest 25° at azimuth 90°, not saved yet.'));
    expect(screen.getByRole('button', { name: /Download .hrz/ })).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].horizon).toEqual({ value: curve, source: { kind: 'manual' } });
    await waitFor(() => expect(settingsSaves).toHaveLength(1));
    expect(settingsSaves[0]).toMatchObject({ scope: 'rig', site_id: backyard.id, revision: 0 });
    await waitFor(() => expect(screen.getByTestId('rig-site-origin')).toHaveTextContent('the location from Backyard'));
  });

  it('keeps the saved profile when the site step fails, so a second Save does not conflict with it', async () => {
    const { saves } = fixture();
    const backyard = { id: '33333333-3333-4333-8333-333333333333', name: 'Backyard', revision: 1 };
    const rigSettings = { scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null as string | null };
    let settingsCalls = 0;
    server.use(
      http.get('/api/director/v1/preferences', () => HttpResponse.json(ok({ global_id: 'g', presets: {}, sites: [backyard] }))),
      http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok(rigSettings))),
      http.put(`/api/director/v1/preferences/rig/${rig.id}`, async ({ request }) => {
        settingsCalls += 1;
        if (settingsCalls === 1) return HttpResponse.json({ success: false, data: null, error: 'metadata is busy' }, { status: 500 });
        const body = await request.json() as typeof rigSettings;
        return HttpResponse.json(ok({ ...body, revision: body.revision + 1 }));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('tab', { name: 'Site' }));
    fireEvent.change(await screen.findByLabelText('Planning site'), { target: { value: backyard.id } });
    fireEvent.change(screen.getByLabelText('Bortle class'), { target: { value: '5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Rig profile saved, but site and limits could not be saved: metadata is busy');
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    expect(await screen.findByText('Saved rig profile revision 2.')).toBeInTheDocument();
    // The second Save names the revision the first one wrote.
    expect(saves.map(save => save.expected_revision)).toEqual([0, 1]);
    expect(settingsCalls).toBe(2);
  });

  it("sets the rig's Target Scheduler limits over every plan's, and applies them to its projects once saved", async () => {
    fixture();
    const settingsSaves: Array<{ scheduling?: Record<string, unknown>; revision: number }> = [];
    let rigSettings = { scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null as string | null, scheduling: {} as Record<string, unknown> };
    const applies: unknown[] = [];
    let applied = false;
    server.use(
      http.get('/api/director/v1/preferences/global/g', () => HttpResponse.json(ok({ scope: 'global', scope_id: 'g', revision: 1, overrides: { weights: {} }, enabled: null, site_id: null, scheduling: { minimum_altitude_degrees: 25 } }))),
      http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok(rigSettings))),
      http.put(`/api/director/v1/preferences/rig/${rig.id}`, async ({ request }) => {
        const body = await request.json() as typeof rigSettings;
        settingsSaves.push(body);
        rigSettings = { ...body, revision: body.revision + 1 };
        return HttpResponse.json(ok(rigSettings));
      }),
      http.get(`/api/director/v1/rigs/${rig.id}/scheduling`, () => HttpResponse.json(ok(compared(applied ? [] : [
        { name: 'Hand made', state: 1, plan: null, changes: [{ label: 'minimum altitude', was: '0°', now: '25°' }] },
        { name: 'Heart Nebula', state: 2, plan: { id: 'p', name: 'Heart', revision: 1 }, changes: [{ label: 'meridian window', was: 'off', now: '20 min' }] },
      ])))),
      http.post(`/api/director/v1/rigs/${rig.id}/scheduling/apply`, async ({ request }) => {
        applies.push(await request.json());
        applied = true;
        return HttpResponse.json(ok({ ...compared([]), applied: true }));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('tab', { name: 'Limits and delivery' }));
    const fields = await screen.findByRole('group', { name: 'Rig Target Scheduler limits' });
    // Empty, the rig follows every plan's limit and says so.
    await waitFor(() => expect(within(fields).getByRole('spinbutton', { name: 'Minimum altitude' })).toHaveAttribute('placeholder', '25°'));
    const projects = screen.getByRole('region', { name: 'Target Scheduler projects' });
    expect(await within(projects).findByTestId('rig-scheduling-summary')).toHaveTextContent('2 of 3 projects in RedCat 61 differ.');
    expect(within(projects).getByText('meridian window off → 20 min')).toBeInTheDocument();
    expect(within(projects).getByText(/Heart's own limits/)).toBeInTheDocument();
    expect(within(projects).getByText('Inactive')).toBeInTheDocument();
    expect(within(projects).getByText('Not set, so each project keeps its own: horizon offset.')).toBeInTheDocument();

    // An edit waits for Save before anything is applied.
    fireEvent.change(within(fields).getByRole('spinbutton', { name: 'Meridian window' }), { target: { value: '20' } });
    const apply = within(projects).getByRole('button', { name: 'Apply to 2 projects' });
    expect(apply).toBeDisabled();
    expect(within(projects).getByText('Save the rig profile first')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(settingsSaves).toHaveLength(1));
    expect(settingsSaves[0].scheduling).toEqual({ meridian_window_minutes: 20 });
    await waitFor(() => expect(within(projects).getByRole('button', { name: 'Apply to 2 projects' })).toBeEnabled());
    fireEvent.click(within(projects).getByRole('button', { name: 'Apply to 2 projects' }));
    expect(await within(projects).findByText('Wrote the limits into 2 projects.')).toBeInTheDocument();
    expect(applies).toEqual([{ digest: 'a'.repeat(64) }]);
    await waitFor(() => expect(within(projects).getByTestId('rig-scheduling-summary')).toHaveTextContent('The one project in RedCat 61 has these limits.'));
  });

  it("sets the rig's forecast timings over every rig's and saves them with the rig profile", async () => {
    fixture();
    const settingsSaves: Array<{ timing?: Record<string, unknown>; scheduling?: Record<string, unknown>; revision: number }> = [];
    let rigSettings = { scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null as string | null, scheduling: {} as Record<string, unknown> };
    server.use(
      http.get('/api/director/v1/preferences/global/g', () => HttpResponse.json(ok({ scope: 'global', scope_id: 'g', revision: 1, overrides: { weights: {} }, enabled: null, site_id: null, timing: { dither_seconds: 25 } }))),
      http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok(rigSettings))),
      http.put(`/api/director/v1/preferences/rig/${rig.id}`, async ({ request }) => {
        const body = await request.json() as typeof rigSettings & { timing?: Record<string, unknown> };
        settingsSaves.push(body);
        rigSettings = { ...body, revision: body.revision + 1 };
        return HttpResponse.json(ok(rigSettings));
      }),
    );
    mount();
    fireEvent.click(await screen.findByRole('tab', { name: 'Limits and delivery' }));
    const fields = await screen.findByRole('group', { name: 'Rig forecast timings' });
    // Empty, each timing follows every rig's or the default, and says which.
    await waitFor(() => expect(within(fields).getByRole('spinbutton', { name: 'Dither' })).toHaveAttribute('placeholder', '25 s'));
    expect(within(fields).getByText('from every rig')).toBeInTheDocument();
    expect(within(fields).getByRole('spinbutton', { name: 'Download' })).toHaveAttribute('placeholder', '15 s');
    expect(within(fields).getByRole('spinbutton', { name: 'Autofocus every' })).toHaveAttribute('placeholder', 'off');

    fireEvent.change(within(fields).getByRole('spinbutton', { name: 'Download' }), { target: { value: '4.5' } });
    fireEvent.change(within(fields).getByRole('spinbutton', { name: 'Autofocus every' }), { target: { value: '60' } });
    expect(within(fields).getAllByText('set here')).toHaveLength(2);
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(settingsSaves).toHaveLength(1));
    expect(settingsSaves[0].timing).toEqual({ download_seconds: 4.5, autofocus_every_minutes: 60 });
    expect(settingsSaves[0].scheduling).toEqual({});
    // Clearing one inherits again.
    fireEvent.click(within(fields).getByRole('button', { name: 'Inherit download' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(settingsSaves).toHaveLength(2));
    expect(settingsSaves[1].timing).toEqual({ autofocus_every_minutes: 60 });
  });

  it('shows the saved site and limits in the first render with them, with nothing unsaved', async () => {
    fixture();
    const backyard = { id: '33333333-3333-4333-8333-333333333333', name: 'Backyard', revision: 1 };
    const defaults = { global_id: 'g', presets: {}, sites: [backyard] };
    server.use(
      http.get('/api/director/v1/preferences', () => HttpResponse.json(ok(defaults))),
      http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => HttpResponse.json(ok({ scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: backyard.id, scheduling: { meridian_window_minutes: 20 } }))),
    );
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    client.setQueryData(['observingDefaults'], defaults);
    // Read the DOM at every commit once the rig's settings are in: a render
    // that shows no site, empty limits or Unsaved changes beside them is what
    // a test or a person can catch between two commits.
    const shown: string[] = [];
    const record = () => {
      const site = document.querySelector<HTMLSelectElement>('select[aria-label="Planning site"]');
      const meridian = document.querySelector<HTMLInputElement>('[aria-label="Rig Target Scheduler limits"] input[aria-label="Meridian window"]');
      if (site && !site.disabled && meridian) shown.push(`${site.value} ${meridian.value} ${!!screen.queryByText('Unsaved changes')}`);
    };
    mount(true, client, record);
    await waitFor(() => expect(screen.getByLabelText('Planning site')).toHaveValue(backyard.id));
    expect(shown.length).toBeGreaterThan(0);
    expect(shown.filter(values => values !== `${backyard.id} 20 false`)).toEqual([]);
  });

  describe('site and limits saved with the rig settings', () => {
    const backyard = { id: '33333333-3333-4333-8333-333333333333', name: 'Backyard', revision: 1 };
    const ridge = { id: '44444444-4444-4444-8444-444444444444', name: 'Ridge', revision: 1 };
    type Settings = { scope: string; scope_id: string; revision: number; overrides: { weights: object }; enabled: null; site_id: string | null; scheduling: Record<string, unknown> };
    // The rig settings server, refusing a save that names an old revision.
    function settingsServer() {
      const state = { current: { scope: 'rig', scope_id: rig.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null, scheduling: { meridian_window_minutes: 20 } } as Settings, saves: [] as Settings[], reads: 0 };
      server.use(
        http.get('/api/director/v1/preferences', () => HttpResponse.json(ok({ global_id: 'g', presets: {}, sites: [backyard, ridge] }))),
        http.get('/api/director/v1/preferences/site/:id', ({ params }) => HttpResponse.json(ok({ scope: 'site', scope_id: params.id, revision: 0, overrides: { weights: {} }, enabled: null, site_id: null, scheduling: {} }))),
        http.get(`/api/director/v1/preferences/rig/${rig.id}`, () => { state.reads += 1; return HttpResponse.json(ok(state.current)); }),
        http.put(`/api/director/v1/preferences/rig/${rig.id}`, async ({ request }) => {
          const body = await request.json() as Settings;
          state.saves.push(body);
          if (body.revision !== state.current.revision) return HttpResponse.json({ success: false, data: null, error: 'stale' }, { status: 409 });
          state.current = { ...body, revision: body.revision + 1 };
          return HttpResponse.json(ok(state.current));
        }),
      );
      return state;
    }
    async function openSite() {
      fireEvent.click(await screen.findByRole('tab', { name: 'Site' }));
      const site = await screen.findByLabelText('Planning site');
      await waitFor(() => expect(site).toBeEnabled());
      return site;
    }
    const meridian = () => within(screen.getByRole('group', { name: 'Rig Target Scheduler limits' })).getByRole('spinbutton', { name: 'Meridian window' });

    it('refuses a save over settings changed elsewhere, overwrites nothing, and says the profile was saved', async () => {
      const { saves } = fixture();
      const settings = settingsServer();
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
      mount(true, client);
      const site = await openSite();
      fireEvent.change(site, { target: { value: backyard.id } });
      fireEvent.change(screen.getByLabelText('Bortle class'), { target: { value: '6' } });
      settings.current = { ...settings.current, revision: 1, scheduling: { meridian_window_minutes: 30 } };
      await act(() => client.refetchQueries({ queryKey: ['observingSettings', 'rig', rig.id] }));
      expect(site).toHaveValue(backyard.id);
      fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
      const alert = await screen.findByText(/Its planning site and Target Scheduler limits changed since you loaded them/);
      expect(alert).toHaveTextContent(/^The rig profile was saved\./);
      expect(screen.queryByText(/This rig changed since you loaded it/)).not.toBeInTheDocument();
      expect(saves).toHaveLength(1);
      expect(saves[0].sky_quality?.value).toEqual({ bortle_class: 6, sqm_mag_per_arcsec2: null });
      expect(settings.saves).toEqual([expect.objectContaining({ revision: 0, site_id: backyard.id, scheduling: { meridian_window_minutes: 20 } })]);
      expect(settings.current).toMatchObject({ revision: 1, site_id: null, scheduling: { meridian_window_minutes: 30 } });
      // Reload drops the edits made over the old settings and shows the new ones.
      fireEvent.click(within(alert).getByRole('button', { name: 'Reload' }));
      await waitFor(() => expect(site).toHaveValue(''));
      fireEvent.click(screen.getByRole('tab', { name: 'Limits and delivery' }));
      expect(meridian()).toHaveValue(30);
    });

    it('reads the rig again on coming back, but never over unsaved edits', async () => {
      fixture();
      const settings = settingsServer();
      mount();
      const site = await openSite();
      const comeBack = () => act(() => { focusManager.setFocused(false); focusManager.setFocused(true); });
      // No edits: coming back reads the rig's settings again.
      let reads = settings.reads;
      comeBack();
      await waitFor(() => expect(settings.reads).toBe(reads + 1));
      fireEvent.change(site, { target: { value: backyard.id } });
      fireEvent.change(screen.getByLabelText('Bortle class'), { target: { value: '6' } });
      fireEvent.click(screen.getByRole('tab', { name: 'Limits and delivery' }));
      fireEvent.change(meridian(), { target: { value: '45' } });
      // With edits, it does not: a read would replace them.
      reads = settings.reads;
      comeBack();
      await new Promise(resolve => setTimeout(resolve, 50));
      expect(settings.reads).toBe(reads);
      focusManager.setFocused(undefined);
      expect(meridian()).toHaveValue(45);
      fireEvent.click(screen.getByRole('tab', { name: 'Site' }));
      expect(site).toHaveValue(backyard.id);
      expect(screen.getByLabelText('Bortle class')).toHaveValue(6);
      expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    });

    it('keeps a site cleared to None while a limit is edited after it', async () => {
      fixture();
      const settings = settingsServer();
      settings.current = { ...settings.current, site_id: backyard.id };
      mount();
      const site = await openSite();
      await waitFor(() => expect(site).toHaveValue(backyard.id));
      fireEvent.change(site, { target: { value: '' } });
      fireEvent.click(screen.getByRole('tab', { name: 'Limits and delivery' }));
      fireEvent.change(meridian(), { target: { value: '45' } });
      fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
      await waitFor(() => expect(settings.saves).toHaveLength(1));
      expect(settings.saves[0]).toMatchObject({ revision: 0, site_id: null, scheduling: { meridian_window_minutes: 45 } });
    });

    it('treats a site put back to the saved one as unedited, and Save clears the edits', async () => {
      fixture();
      const settings = settingsServer();
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
      const refetch = () => act(() => client.refetchQueries({ queryKey: ['observingSettings', 'rig', rig.id] }));
      mount(true, client);
      const site = await openSite();
      fireEvent.change(site, { target: { value: backyard.id } });
      expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
      fireEvent.change(site, { target: { value: '' } });
      expect(screen.queryByText('Unsaved changes')).not.toBeInTheDocument();
      // Unedited again, the site follows a newer copy.
      settings.current = { ...settings.current, revision: 1, site_id: ridge.id };
      await refetch();
      await waitFor(() => expect(site).toHaveValue(ridge.id));

      fireEvent.click(screen.getByRole('tab', { name: 'Limits and delivery' }));
      fireEvent.change(meridian(), { target: { value: '45' } });
      fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
      expect(await screen.findByText('Saved rig profile revision 1.')).toBeInTheDocument();
      expect(settings.saves).toEqual([expect.objectContaining({ revision: 1, site_id: ridge.id, scheduling: { meridian_window_minutes: 45 } })]);
      // Saved, the fields follow the next copy too.
      settings.current = { ...settings.current, revision: 3, site_id: backyard.id, scheduling: { meridian_window_minutes: 50 } };
      await refetch();
      await waitFor(() => expect(meridian()).toHaveValue(50));
      fireEvent.click(screen.getByRole('tab', { name: 'Site' }));
      expect(site).toHaveValue(backyard.id);
    });
  });

  it('offers a Reload after a lost race', async () => {
    fixture(true); mount();
    fireEvent.click(await screen.findByRole('button', { name: 'Save rig profile' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('This rig changed since you loaded it');
    fireEvent.click(within(alert).getByRole('button', { name: 'Reload' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Save rig profile' })).toBeEnabled());
  });

  it('sets the rig\'s mode, showing the guess until one is chosen and what Director needs', async () => {
    const { saves } = fixture();
    mount();
    const modes = await screen.findByRole('radiogroup', { name: 'Who runs this rig' });
    // Not set: the guess is said, and neither mode is chosen, so either,
    // the guess too, sets it in one click.
    expect(within(modes).getByLabelText('Target Scheduler')).not.toBeChecked();
    expect(within(modes).getByLabelText('Director')).not.toBeChecked();
    expect(screen.getByText('Not set. PSF Guard plans this rig as Target Scheduler, from what the rig has reported.')).toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'What Director needs' })).toBeNull();
    fireEvent.click(within(modes).getByLabelText('Target Scheduler'));
    expect(within(modes).getByLabelText('Target Scheduler')).toBeChecked();
    expect(screen.queryByText(/^Not set\./)).toBeNull();
    fireEvent.click(within(modes).getByLabelText('Director'));
    const needs = screen.getByRole('list', { name: 'What Director needs' });
    expect(needs).toHaveTextContent('Pair the N.I.N.A. Director plugin with this rig.');
    expect(screen.queryByText(/^Not set\./)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Save rig profile' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].mode).toBe('director');
  });
});
