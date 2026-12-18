import { describe, expect, it } from 'vitest';
import { fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, useLocation } from 'react-router-dom';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import Overview from '../Overview';
import { ago, percentDone, projectFamilies, stateLabel } from '../libraryFamilies';
import { setDisplayPreferences, useDisplayPreferences } from '../../../hooks/useDisplayPreferences';
import { ROW_COLUMNS } from '../projectRowColumns';

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null, status: 'ready' });
}

function project(id: number, name: string, guid: string | null, accepted: number, desired: number, latest: number) {
  return {
    id, guid, profile_id: 'profile', profile_name: 'Profile', name, display_name: name, description: null, has_files: true, state: 1, target_count: 1,
    total_images: accepted + 5, accepted_images: accepted, rejected_images: 2, pending_images: 3, total_desired: desired, files_found: accepted + 5, files_missing: 0,
    date_range: { earliest: latest - 86_400 * 3, latest, span_days: 3 }, filters_used: ['Ha'], recent_images: [], flats_handling: 0, smart_exposure_order: false,
  };
}

let search = '';
function LocationProbe() {
  search = useLocation().search;
  return null;
}

function wrapper(route: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}><MemoryRouter initialEntries={[route]}>{children}<LocationProbe /></MemoryRouter></QueryClientProvider>;
  };
}

const now = Math.floor(Date.now() / 1000);
const shared = 'AAAAAAAA-0000-4000-8000-000000000001';

function twoRigs() {
  // Both databases answer with the same rows, so the shared GUID appears in each: one plan, two rigs.
  server.use(
    http.get('/api/databases', () => ok([{ id: 'redcat', name: 'RedCat', path: '/a.sqlite' }, { id: 'c925', name: 'C925', path: '/b.sqlite' }])),
    http.get('/api/db/:dbId/projects/overview', () => ok([project(1, 'Heart Nebula', shared, 10, 40, now - 3_600 * 5), project(2, 'Loner', null, 3, 0, now - 86_400 * 2)])),
    http.get('/api/db/:dbId/targets/overview', () => ok([])),
    http.get('/api/db/:dbId/stats/overall', () => ok({ total_projects: 2, active_projects: 2, total_targets: 2, active_targets: 2, total_images: 40, accepted_images: 26, rejected_images: 4, pending_images: 6, total_desired: 80, files_found: 40, files_missing: 0, unique_filters: ['Ha'], date_range: { earliest: now - 86_400 * 3, latest: now - 3_600 * 5 }, recent_activity: [] })),
    http.get('/api/settings/export', () => ok({ default_layout: 'flat' })),
  );
}

describe('compact Library', () => {
  it('shows one row of pills per project, wraps a plan shot by two rigs in an outer pill, and opens the full card on request', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    render(<Overview />, { wrapper: wrapper('/') });
    const family = await screen.findByTestId('library-family');
    // The outer pill sums both rigs: 20 of 80 desired, and names the databases.
    expect(within(family).getByText('2 rigs')).toBeInTheDocument();
    expect(within(family).getByText('20 / 80 · 25%')).toBeInTheDocument();
    expect(within(family).getByText(/^(RedCat · C925|C925 · RedCat)$/)).toBeInTheDocument();
    expect(within(family).getAllByTestId('library-row')).toHaveLength(2);
    // Each row: name, database, state, progress, grading and dates as pills; no card body.
    const rows = screen.getAllByTestId('library-row');
    expect(rows).toHaveLength(4);
    const heart = rows[0];
    expect(within(heart).getByRole('button', { name: 'Open Heart Nebula image grid' })).toBeInTheDocument();
    expect(within(heart).getByText('Active')).toBeInTheDocument();
    expect(within(heart).getByText('10 / 40 · 25%')).toBeInTheDocument();
    expect(within(heart).getByTitle('10 accepted, 2 rejected, 3 pending')).toBeInTheDocument();
    expect(within(heart).getByText(/5 h ago/)).toBeInTheDocument();
    expect(document.querySelector('.project-card')).toBeNull();
    // A project without a goal says how many images it has instead.
    const loner = screen.getAllByTestId('library-row').find(row => within(row).queryByText('Loner'))!;
    expect(within(loner).getByText('8 images')).toBeInTheDocument();
    // Opening one row shows the whole card for that project only, and Less folds it away.
    fireEvent.click(within(heart).getByRole('button', { name: 'Show details for Heart Nebula' }));
    const card = document.querySelector('.project-card')!;
    expect(card).not.toBeNull();
    expect(within(card as HTMLElement).getByText('Desired progress')).toBeInTheDocument();
    expect(screen.getAllByTestId('library-row')).toHaveLength(3);
    fireEvent.click(within(card as HTMLElement).getByRole('button', { name: 'Hide details for Heart Nebula' }));
    expect(document.querySelector('.project-card')).toBeNull();
    // Detailed brings every card back, and the choice is the shared display preference.
    fireEvent.click(screen.getByRole('radio', { name: 'Detailed' }));
    expect(document.querySelectorAll('.project-card')).toHaveLength(4);
    expect(screen.queryByTestId('library-row')).toBeNull();
    expect(renderHook(() => useDisplayPreferences()).result.current.libraryDensity).toBe('detailed');
    // A card folds to a row in the detailed view too, and opens again.
    const second = document.querySelectorAll('.project-card')[1] as HTMLElement;
    const name = within(second).getByRole('button', { name: /image grid/ }).getAttribute('aria-label')!.replace(/^Open | image grid$/g, '');
    fireEvent.click(within(second).getByRole('button', { name: `Hide details for ${name}` }));
    expect(document.querySelectorAll('.project-card')).toHaveLength(3);
    expect(screen.getAllByTestId('library-row')).toHaveLength(1);
    fireEvent.click(screen.getByRole('button', { name: `Show details for ${name}` }));
    expect(document.querySelectorAll('.project-card')).toHaveLength(4);
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
  });

  it('opens the project the user came from on its own and lets them fold it', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    render(<Overview />, { wrapper: wrapper('/?db=c925&project=2') });
    const card = await screen.findByText('Loner', { selector: '.project-title' });
    expect(card.closest('.project-card')).toHaveAttribute('data-current-project', 'true');
    fireEvent.click(screen.getByRole('button', { name: 'Hide details for Loner' }));
    expect(document.querySelector('.project-card')).toBeNull();
    expect(screen.getAllByTestId('library-row')).toHaveLength(4);
  });

  it('flags calibration with a pill that opens the report, and Show narrows to it', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    // Only C925's Loner has a finding; its health is per database.
    server.use(
      http.get('/api/db/:dbId/calibration-health', ({ params }) => ok({
        running: false,
        projects: params.dbId === 'c925'
          ? [{ project_id: 2, level: 'poor', poor_lights: 4, check_lights: 0, checked: 8, computed_at: 1 },
            { project_id: 1, level: null, poor_lights: 0, check_lights: 0, checked: 15, computed_at: 1 }]
          : [],
      })),
      http.get('/api/db/c925/projects/2/calibration-report', () => ok({ warnings: [], kinds: [], nights: [], lights_missing_files: 0 })),
      http.get('/api/db/c925/projects/2/calibration-health', () => ok({ running: false, computed_at: 1, health: {
        project_id: 2, level: 'poor', checked: 8, missing_files: 0, poor_lights: 4, check_lights: 0,
        findings: [{ code: 'no_library', level: 'poor', reason: 'No calibration frames match its camera and settings', lights: 4,
          nights: [{ night: '2026-07-01', filter: 'SII', lights: 4 }] }],
      } })),
    );
    render(<Overview />, { wrapper: wrapper('/') });
    const pill = await screen.findByRole('button', { name: 'Calibration Poor for Loner' });
    expect(screen.getAllByRole('button', { name: /^Calibration (Poor|Check) for/ })).toHaveLength(1);
    fireEvent.click(pill);
    expect(await screen.findByText('No calibration frames match its camera and settings: 4 lights')).toBeInTheDocument();
    expect(screen.getByText('2026-07-01 SII: 4')).toBeInTheDocument();
  });

  it('gives every row and family head a cell for each column, in one order, empty where a pill is missing', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    // Only C925's Loner has a calibration finding.
    server.use(
      http.get('/api/db/:dbId/calibration-health', ({ params }) => ok({
        running: false,
        projects: params.dbId === 'c925' ? [{ project_id: 2, level: 'poor', poor_lights: 4, check_lights: 0, checked: 8, computed_at: 1 }] : [],
      })),
    );
    render(<Overview />, { wrapper: wrapper('/') });
    await screen.findByRole('button', { name: 'Calibration Poor for Loner' });
    const columnsOf = (row: Element) => [...row.children].map(cell => cell.getAttribute('data-column'));
    const cell = (row: Element, column: string) => row.querySelector(`:scope > [data-column='${column}']`)!;

    // The Library's columns sit in one grid; each row is a subgrid of it.
    const groups = document.querySelector('.library-groups')!;
    const rows = screen.getAllByTestId('library-row');
    const head = document.querySelector('.library-family-head')!;
    expect(rows).toHaveLength(4);
    for (const row of [...rows, head]) {
      expect(groups.contains(row)).toBe(true);
      expect(columnsOf(row)).toEqual([...ROW_COLUMNS]);
    }

    // A missing pill leaves its cell in place, empty, so later columns keep their x.
    const loners = rows.filter(row => within(row).queryByText('Loner'));
    const flagged = loners.find(row => within(row).queryByRole('button', { name: 'Calibration Poor for Loner' }))!;
    const clean = loners.find(row => row !== flagged)!;
    expect(cell(flagged, 'calibration')).not.toBeEmptyDOMElement();
    expect(cell(clean, 'calibration')).toBeEmptyDOMElement();
    expect(cell(clean, 'views')).toHaveTextContent('SequenceStacks');
    // Planning is off here, so no row has the plan button.
    for (const row of rows) expect(cell(row, 'plan')).toBeEmptyDOMElement();

    // The family head fills the columns it has a pill for and leaves the rest empty.
    expect(within(cell(head, 'name') as HTMLElement).getByText('2 rigs')).toBeInTheDocument();
    expect(cell(head, 'progress')).toHaveTextContent('20 / 80 · 25%');
    expect(cell(head, 'dates')).toHaveTextContent(/5 h ago/);
    for (const column of ['fold', 'state', 'grades', 'calibration', 'views', 'plan']) {
      expect(cell(head, column)).toBeEmptyDOMElement();
    }

    // The name carries its full text in a tooltip for when it is cut short.
    expect(within(rows[0]).getByRole('button', { name: /image grid$/ })).toHaveAttribute('title', 'Heart Nebula');
  });

  it('draws its toolbar in the shared pills, set while a filter in the address narrows the list', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    render(<Overview />, { wrapper: wrapper('/?show=active&dbfilter=c925&q=heart') });
    const database = await screen.findByRole('combobox', { name: 'Filter projects by database' });
    const pill = (element: HTMLElement) => element.closest('.toolbar-pill, .toolbar-search')!;
    expect(database).toHaveValue('c925');
    expect(pill(database)).toHaveClass('is-set');
    expect(pill(screen.getByRole('combobox', { name: 'Show projects' }))).toHaveClass('is-set');
    expect(pill(screen.getByRole('searchbox', { name: 'Search projects or targets' }))).toHaveClass('is-set');
    // Sorting arranges the list; it narrows nothing.
    expect(pill(screen.getByRole('combobox', { name: 'Sort within groups' }))).not.toHaveClass('is-set');
    // Compact / Detailed is the segmented group, its choice a checked radio.
    expect(screen.getByRole('radiogroup', { name: 'Project view' })).toHaveClass('tool-segmented');
    expect(screen.getByRole('radio', { name: 'Compact' })).toHaveAttribute('aria-checked', 'true');
  });

  it("keeps the Database filter on the header's whole database, and moves the header with it", async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    // The header shows All projects for C925, while an older filter names RedCat.
    render(<Overview />, { wrapper: wrapper('/?db=c925&dbfilter=redcat') });
    const database = await screen.findByRole('combobox', { name: 'Filter projects by database' });
    await waitFor(() => expect(database).toHaveValue('c925'));
    expect(new URLSearchParams(search).get('dbfilter')).toBe('c925');
    // Choosing another database here moves the header's database too.
    fireEvent.change(database, { target: { value: 'redcat' } });
    await waitFor(() => expect(new URLSearchParams(search).get('db')).toBe('redcat'));
    expect(new URLSearchParams(search).get('dbfilter')).toBe('redcat');
    // All databases leaves the header without a database.
    fireEvent.change(database, { target: { value: 'all' } });
    await waitFor(() => expect(new URLSearchParams(search).has('db')).toBe(false));
    expect(new URLSearchParams(search).has('dbfilter')).toBe(false);
    expect(database).toHaveValue('all');
  });

  it('leaves the Database filter alone for a parked slug no database has', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    render(<Overview />, { wrapper: wrapper('/?db=parked') });
    expect(await screen.findAllByTestId('library-row')).toHaveLength(4);
    expect(screen.getByRole('combobox', { name: 'Filter projects by database' })).toHaveValue('all');
    expect(new URLSearchParams(search).has('dbfilter')).toBe(false);
  });

  it('leaves the Database filter alone while the header shows a project', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    render(<Overview />, { wrapper: wrapper('/?db=c925&project=1&dbfilter=redcat') });
    const database = await screen.findByRole('combobox', { name: 'Filter projects by database' });
    expect(database).toHaveValue('redcat');
    fireEvent.change(database, { target: { value: 'all' } });
    await waitFor(() => expect(new URLSearchParams(search).has('dbfilter')).toBe(false));
    expect(new URLSearchParams(search).get('db')).toBe('c925');
    expect(new URLSearchParams(search).get('project')).toBe('1');
  });

  it('narrows the Library to projects with calibration issues', async () => {
    setDisplayPreferences({ showNightChip: true, showAllChip: true, showCalibrationChip: true, advanceOnGrade: true, projectPickerGrouping: 'activity', libraryDensity: 'compact' });
    twoRigs();
    server.use(
      http.get('/api/db/:dbId/calibration-health', ({ params }) => ok({
        running: false,
        projects: params.dbId === 'redcat' ? [{ project_id: 2, level: 'check', poor_lights: 0, check_lights: 1, checked: 8, computed_at: 1 }] : [],
      })),
    );
    render(<Overview />, { wrapper: wrapper('/?show=calibration') });
    await screen.findByRole('button', { name: 'Calibration Check for Loner' });
    const rows = screen.getAllByTestId('library-row');
    expect(rows).toHaveLength(1);
    expect(within(rows[0]).getByText('Loner')).toBeInTheDocument();
  });

  it('groups by GUID, sums progress, and names states', () => {
    const a = { ...project(1, 'Heart', shared, 10, 40, 100), db_id: 'a', db_name: 'A' };
    const b = { ...project(2, 'Heart', shared.toLowerCase(), 5, 20, 200), db_id: 'b', db_name: 'B' };
    const c = { ...project(3, 'Loner', null, 1, 0, 50), db_id: 'a', db_name: 'A' };
    const families = projectFamilies([a, c, b]);
    expect(families.map(f => f.members.length)).toEqual([2, 1]);
    expect(families[0]).toMatchObject({ name: 'Heart', accepted: 15, desired: 60, earliest: 100 - 86_400 * 3, latest: 200 });
    expect(percentDone(15, 60)).toBe(25);
    expect(percentDone(3, 0)).toBeNull();
    expect(ago(null, 0)).toBeNull();
    expect(ago(1000, 1000 * 1000 + 30 * 60 * 1000)).toBe('just now');
    expect(ago(1000, 1000 * 1000 + 5 * 3600 * 1000)).toBe('5 h ago');
    expect(ago(1000, 1000 * 1000 + 3 * 86_400 * 1000)).toBe('3 d ago');
    expect([0, 1, 2, 3, 9].map(stateLabel)).toEqual(['Draft', 'Active', 'Inactive', 'Closed', 'State 9']);
  });
});
