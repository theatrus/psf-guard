import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, describe, expect, it } from 'vitest';
import { stepControl } from '../../api/stepControls';
import type { SliderControl } from '../../api/stepControls';
import type {
  StudioEditCommand,
  StudioPictureTree,
  StudioTreeRow,
} from '../../api/types';
import { __resetForTest } from '../../hooks/previewPoll';
import { server } from '../../test/msw-server';
import StudioPicture from '../StudioPicture';

const ID = '0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0';
const TONE = '11111111-1111-4111-8111-111111111111';
const TONE_LAYER = '22222222-2222-4222-8222-222222222222';
const HA_LAYER = '33333333-3333-4333-8333-333333333333';
const STRETCH = '44444444-4444-4444-8444-444444444444';
const DRAFT_A = 'a'.repeat(64);
const DRAFT_B = 'b'.repeat(64);

const ok = <T,>(data: T) => HttpResponse.json({ success: true, data, error: null });

function row(partial: Partial<StudioTreeRow> & Pick<StudioTreeRow, 'row' | 'name'>): StudioTreeRow {
  return {
    key: JSON.stringify(partial.row),
    section: 'picture',
    place: 'final',
    words: '',
    depth: 0,
    notes: [],
    ...partial,
    edit: { controls: [], removable: false, in_studio: [], ...partial.edit },
  };
}

/** A picture's tree as the server lists it: the final picture, a Tone and
 *  color layer, a layer of H-alpha, and the H-alpha input with its Stretch
 *  step and its stack. */
function tree(change: { exposure?: number; opacity?: number; draft?: string; revision?: number } = {}): StudioPictureTree {
  const revision = change.revision ?? 3;
  return {
    id: ID,
    name: 'Iris',
    project_id: 1,
    target_id: 42,
    revision,
    saved_at: 1_795_825_165,
    saved_by: 'ana',
    saved_from: 'Observatory Mac',
    source: change.draft ? { draft: change.draft } : { revision },
    recipes: [{ name: 'Narrowband', help: 'The narrowband inputs through a palette.', chosen: true }],
    palettes: [{ name: 'SHO', chosen: true }, { name: 'HOO', chosen: false }],
    rows: [
      row({
        row: 'final',
        name: 'Final picture',
        words: 'every step',
        edit: {
          controls: [],
          removable: false,
          picture: { hdr: false, headroom: 2, hdr_knee: 0.75 },
          in_studio: ['The crop and the rotation are set on the canvas, in PSF Studio.'],
        },
      }),
      row({ row: 'combined', name: 'Combined', words: 'every layer', place: 'combined' }),
      row({
        row: { layer: TONE_LAYER },
        section: 'layers',
        name: 'Tone and color',
        words: 'every layer beneath',
        place: { layer: { layer: TONE_LAYER, alone: false } },
        on: true,
        edit: {
          step: TONE,
          layer: TONE_LAYER,
          operation: 'Tone and color',
          controls: [
            { id: 'exposure', value: change.exposure ?? 0 },
            { id: 'contrast', value: 0 },
            { id: 'texture', value: 0 },
          ],
          opacity: 1,
          removable: true,
          in_studio: ['A mask is added in PSF Studio.'],
        },
      }),
      row({
        row: { layer: HA_LAYER },
        section: 'layers',
        name: 'Ha in red',
        words: `screen · ${Math.round((change.opacity ?? 1) * 100)}%`,
        place: { layer: { layer: HA_LAYER, alone: false } },
        on: true,
        edit: {
          layer: HA_LAYER,
          controls: [],
          opacity: change.opacity ?? 1,
          blend: 'screen',
          removable: false,
          in_studio: ['The input a layer shows, its color and its place among the layers are set in PSF Studio.'],
        },
      }),
      row({
        row: { input: 'ha' },
        section: 'inputs',
        name: 'Ha',
        words: '1 step',
        place: { input_result: 'ha' },
        input: 'ha',
        edit: {
          controls: [],
          removable: false,
          in_studio: ['Inputs are added, and their steps added and ordered, in PSF Studio.'],
        },
      }),
      row({
        row: { input_step: { channel: 'ha', step: STRETCH } },
        section: 'inputs',
        name: 'Stretch',
        words: 'Generalized hyperbolic · every input',
        place: { input: { channel: 'ha', after: STRETCH } },
        depth: 1,
        input: 'ha',
        on: true,
        notes: ['Tool not run: the server runs it before it renders the picture.'],
        edit: {
          step: STRETCH,
          operation: 'Stretch',
          controls: [
            { id: 'model/type', value: 'ghs' },
            { id: 'ghs/stretch_factor', value: 1 },
            { id: 'ghs/symmetry_point', value: 0.2 },
            { id: 'sky_floor', value: 0 },
            { id: 'core_compression/amount', value: 0 },
          ],
          removable: false,
          in_studio: [],
        },
      }),
      row({
        row: { input_stack: 'ha' },
        section: 'inputs',
        name: 'Ha stack',
        words: 'as stacked, before any step',
        place: { input: { channel: 'ha', after: null } },
        depth: 1,
        input: 'ha',
      }),
    ],
  };
}

interface Asked {
  edits: { base: unknown; commands: StudioEditCommand[] }[];
  saves: { draft: string; base_revision: number }[];
  statuses: string[];
}

/** A server with the picture at revision 3. An edit answers a draft whose
 *  tree has the last exposure and opacity set. */
function serve(options: { save?: 'conflict'; firstEdit?: 404 } = {}): Asked {
  const asked: Asked = { edits: [], saves: [], statuses: [] };
  let forget = options.firstEdit === 404;
  server.use(
    http.get(`/api/db/test/studio-documents/${ID}/tree`, ({ request }) => {
      const revision = new URL(request.url).searchParams.get('revision');
      return ok(tree({ revision: revision ? Number(revision) : 3 }));
    }),
    http.post(`/api/db/test/studio-documents/${ID}/edit`, async ({ request }) => {
      const body = await request.json() as { base: { draft?: string }; commands: StudioEditCommand[] };
      asked.edits.push(body);
      if (body.base.draft && forget) {
        forget = false;
        return HttpResponse.json(
          { success: false, data: null, error: 'The server no longer has this draft. Post it again.' },
          { status: 404 },
        );
      }
      const refused = body.commands.find((command) => command.command === 'choose_recipe');
      if (refused) {
        return HttpResponse.json(
          { success: false, data: null, error: 'The recipe shows stars. Choose the recipe in PSF Studio.' },
          { status: 400 },
        );
      }
      const all = asked.edits.flatMap((edit) => edit.commands);
      const last = <T extends StudioEditCommand['command']>(name: T) =>
        all.filter((command): command is Extract<StudioEditCommand, { command: T }> => command.command === name).pop();
      const exposure = last('set_step_setting')?.value;
      const opacity = last('set_layer_opacity')?.opacity;
      const draft = asked.edits.length % 2 === 1 ? DRAFT_A : DRAFT_B;
      return ok({
        draft,
        commands: body.commands,
        changed: [JSON.stringify({ layer: TONE_LAYER })],
        tree: tree({
          draft,
          exposure: typeof exposure === 'number' ? exposure : undefined,
          opacity,
        }),
      });
    }),
    http.post(`/api/db/test/studio-documents/${ID}/save`, async ({ request }) => {
      const body = await request.json() as { draft: string; base_revision: number };
      asked.saves.push(body);
      const revisions = [
        { revision: 3, saved_at: 1_795_825_165, saved_by: 'ana', saved_from: 'Observatory Mac' },
        { revision: 4, saved_at: 1_795_826_000, saved_by: 'grace', saved_from: 'Dome PC' },
      ];
      if (options.save === 'conflict') {
        return HttpResponse.json({
          success: false,
          error: 'Revision 4 was saved after the one this save started from',
          data: { id: ID, name: 'Iris', project_id: 1, target_id: 42, revisions },
        }, { status: 409 });
      }
      return ok({ id: ID, name: 'Iris', project_id: 1, target_id: 42, revisions });
    }),
    http.get(`/api/db/test/studio-documents/${ID}/render/status`, ({ request }) => {
      asked.statuses.push(new URL(request.url).search);
      return ok({
        state: 'generating', not_drawn: [], tools_unavailable: [], stage: 'rendering', percent: 40,
      });
    }),
  );
  return asked;
}

function show(search = `db=test&project=1&target=42&revision=3`) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const router = createMemoryRouter(
    [
      { path: '/studio-picture/:documentId', element: <StudioPicture /> },
      { path: '/stacks', element: <p>Stacks page</p> },
    ],
    { initialEntries: [`/studio-picture/${ID}?${search}`] },
  );
  render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}

function rowNames(): string[] {
  return screen.getAllByTestId('studio-picture-tree-row')
    .map((item) => item.querySelector('strong')!.textContent!);
}

async function selectRow(name: string) {
  const treeNav = await screen.findByTestId('studio-picture-tree');
  const strong = within(treeNav).getAllByText(name).find((element) => element.tagName === 'STRONG')!;
  fireEvent.click(strong.closest('button')!);
}

function slider(name: RegExp): HTMLInputElement {
  return screen.getByRole('slider', { name }) as HTMLInputElement;
}

afterEach(() => __resetForTest());

describe('StudioPicture', () => {
  it('lists the rows in the order the server gives them, an input folded until opened', async () => {
    serve();
    show();
    await screen.findByTestId('studio-picture-tree');
    // The server's order: nothing is sorted or regrouped here.
    expect(rowNames()).toEqual(['Final picture', 'Combined', 'Tone and color', 'Ha in red', 'Ha']);
    const headings = screen.getAllByRole('heading', { level: 3 }).map((heading) => heading.textContent);
    expect(headings.slice(0, 3)).toEqual(['Picture', 'Layers', 'Inputs']);

    // An input's steps and its stack are listed once its row is opened,
    // the stack last.
    fireEvent.click(screen.getByRole('button', { name: 'Show the steps of Ha' }));
    expect(rowNames()).toEqual([
      'Final picture', 'Combined', 'Tone and color', 'Ha in red', 'Ha', 'Stretch', 'Ha stack',
    ]);
    expect(screen.getByText('Tool not run: the server runs it before it renders the picture.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Hide the steps of Ha' }));
    expect(rowNames()).toHaveLength(5);
  });

  it('draws a row\'s controls from the control schema', async () => {
    serve();
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Show the steps of Ha' }));
    await selectRow('Stretch');
    const controls = screen.getByRole('complementary', { name: 'Controls of Stretch' });
    // Each control the server lists has the schema's label and range.
    for (const id of ['ghs/stretch_factor', 'ghs/symmetry_point', 'sky_floor', 'core_compression/amount']) {
      const control = stepControl('Stretch', id) as SliderControl;
      expect(control, id).toBeDefined();
      const input = within(controls).getByRole('slider', { name: new RegExp(`^${control.label}`) }) as HTMLInputElement;
      expect(Number(input.min)).toBe(control.min);
      expect(Number(input.max)).toBe(control.max);
    }
    const kind = within(controls).getByRole('combobox', { name: 'Stretch' }) as HTMLSelectElement;
    expect(kind.value).toBe('ghs');
    expect(within(kind).getByRole('option', { name: 'Generalized hyperbolic' })).toBeInTheDocument();
    // A control under a heading is listed under it.
    expect(within(controls).getByRole('heading', { name: 'Core compression' })).toBeInTheDocument();
    // A step of an input has no opacity.
    expect(within(controls).queryByRole('slider', { name: /^Opacity/ })).toBeNull();

    // A layer has its opacity, as a percentage, and its blend.
    await selectRow('Ha in red');
    expect(slider(/^Opacity/).closest('div')!.textContent).toContain('100%');
    expect((screen.getByRole('combobox', { name: 'Blend' }) as HTMLSelectElement).value).toBe('screen');
    // What is edited in PSF Studio is said, with the way there.
    const inStudio = screen.getByRole('region', { name: 'Edited in PSF Studio' });
    expect(within(inStudio).getByText(/its color and its place among the layers/)).toBeInTheDocument();
    expect(within(inStudio).getByRole('link', { name: 'Open in PSF Studio' })).toBeInTheDocument();
  });

  it('sends an edit once a slider rests, and shows the draft\'s render over the last picture', async () => {
    const asked = serve();
    show();
    await selectRow('Tone and color');
    // The saved revision's picture, at the selected row's place.
    const first = await screen.findByTestId('studio-picture-render');
    const firstSrc = new URL(first.getAttribute('src')!, 'http://localhost');
    expect(firstSrc.searchParams.get('revision')).toBe('3');
    expect(firstSrc.searchParams.get('priority')).toBe('interactive');
    expect(JSON.parse(firstSrc.searchParams.get('place')!)).toEqual({ layer: { layer: TONE_LAYER, alone: false } });
    fireEvent.load(first);
    expect(screen.queryByText(/^Rendering/)).toBeNull();

    // A slider that moves sends its last value, once.
    fireEvent.change(slider(/^Exposure/), { target: { value: '0.4' } });
    fireEvent.change(slider(/^Exposure/), { target: { value: '0.8' } });
    expect(slider(/^Exposure/).closest('div')!.textContent).toContain('+0.80');
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(asked.edits[0]).toEqual({
      base: { revision: 3 },
      commands: [{ command: 'set_step_setting', step: TONE, path: 'exposure', value: 0.8 }],
    });

    // The draft's picture is asked for; the last picture stays on screen
    // while the server renders, with what it is doing.
    await waitFor(() => {
      const src = screen.getByTestId('studio-picture-render').getAttribute('src')!;
      expect(new URL(src, 'http://localhost').searchParams.get('draft')).toBe(DRAFT_A);
    });
    const rendering = screen.getByTestId('studio-picture-render');
    expect(rendering).not.toBeVisible();
    expect(screen.getByTestId('studio-picture-previous').getAttribute('src')).toBe(first.getAttribute('src'));
    // The server answers 202: the shared poller follows the draft.
    fireEvent.error(rendering);
    await waitFor(() => expect(asked.statuses.some((search) => search.includes('draft='))).toBe(true));
    const polled = new URLSearchParams(asked.statuses.find((search) => search.includes('draft='))!);
    expect(polled.get('draft')).toBe(DRAFT_A);
    expect(JSON.parse(polled.get('place')!)).toEqual({ layer: { layer: TONE_LAYER, alone: false } });
    expect(await screen.findByText('Rendering. Rendering, 40%')).toBeInTheDocument();
    expect(screen.getByTestId('studio-picture-previous')).toBeInTheDocument();

    // The next edit starts from the draft.
    fireEvent.change(slider(/^Exposure/), { target: { value: '1.2' } });
    await waitFor(() => expect(asked.edits).toHaveLength(2));
    expect(asked.edits[1].base).toEqual({ draft: DRAFT_A });
    await waitFor(() => expect(slider(/^Exposure/).value).toBe('1.2'));
  });

  it('posts every edit again when the server has forgotten the draft', async () => {
    const asked = serve({ firstEdit: 404 });
    show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => expect(screen.getAllByText('screen · 40%').length).toBeGreaterThan(0));
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    // The edit from the draft is not found; both edits go from revision 3.
    await waitFor(() => expect(asked.edits).toHaveLength(3));
    expect(asked.edits[1].base).toEqual({ draft: DRAFT_A });
    expect(asked.edits[2]).toEqual({
      base: { revision: 3 },
      commands: [
        { command: 'set_layer_opacity', layer: HA_LAYER, opacity: 0.4 },
        { command: 'set_layer_blend', layer: HA_LAYER, blend: 'add' },
      ],
    });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('saves the draft as the next revision and opens it', async () => {
    const asked = serve();
    const router = show();
    await selectRow('Ha in red');
    const save = screen.getByRole('button', { name: 'Save' });
    expect(save).toBeDisabled();
    fireEvent.click(screen.getByRole('switch', { name: 'Show Ha in red' }));
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(asked.edits[0].commands).toEqual([{ command: 'set_layer_enabled', layer: HA_LAYER, enabled: false }]);
    await waitFor(() => expect(save).toBeEnabled());
    fireEvent.click(save);
    await waitFor(() => expect(asked.saves).toEqual([{ draft: DRAFT_A, base_revision: 3 }]));
    // The page moves to the revision the save wrote, with nothing unsaved.
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('revision')).toBe('4'));
    expect(await screen.findByText(/^Revision 4/)).toBeInTheDocument();
    expect(screen.queryByText('Unsaved changes')).toBeNull();
    expect(new URLSearchParams(router.state.location.search).get('db')).toBe('test');
    expect(new URLSearchParams(router.state.location.search).get('project')).toBe('1');
  });

  it('asks before discarding, and returns to the saved revision', async () => {
    const asked = serve();
    show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => expect(screen.getAllByText('screen · 40%').length).toBeGreaterThan(0));

    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    const dialog = screen.getByRole('alertdialog');
    expect(dialog.textContent).toContain('The picture returns to revision 3.');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Keep editing' }));
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Discard changes' }));
    await waitFor(() => expect(screen.queryByText('Unsaved changes')).toBeNull());
    expect(screen.getAllByText('screen · 100%').length).toBeGreaterThan(0);
    // The saved revision's picture is shown again.
    const src = screen.getByTestId('studio-picture-render').getAttribute('src')!;
    expect(new URL(src, 'http://localhost').searchParams.get('revision')).toBe('3');
    expect(asked.saves).toEqual([]);
  });

  it('says who saved a newer revision when a save is refused, and offers to open it', async () => {
    const asked = serve({ save: 'conflict' });
    const router = show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled());
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toContain('Revision 4 was saved by grace from Dome PC');
    expect(dialog.textContent).toContain('Your changes are not saved.');
    // The changes stay until the person chooses.
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Open the newer version' }));
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('revision')).toBe('4'));
    await waitFor(() => expect(screen.queryByText('Unsaved changes')).toBeNull());
  });

  it('asks before the page is left with unsaved changes', async () => {
    const asked = serve();
    const router = show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    // Selecting another row stays on the page.
    await selectRow('Combined');
    expect(screen.queryByRole('alertdialog')).toBeNull();

    await act(async () => { void router.navigate('/stacks?db=test&project=1'); });
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toContain('Leave with unsaved changes to this picture?');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Stay' }));
    expect(router.state.location.pathname).toBe(`/studio-picture/${ID}`);
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();

    await act(async () => { void router.navigate('/stacks?db=test&project=1'); });
    fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Leave without saving' }));
    expect(await screen.findByText('Stacks page')).toBeInTheDocument();
    expect(asked.saves).toEqual([]);
  });

  it('opens the revision and the row its address names, and the newest when it names none', async () => {
    serve();
    const key = JSON.stringify({ layer: HA_LAYER });
    const router = show(`db=test&project=1&target=42&revision=3&row=${encodeURIComponent(key)}`);
    const selected = await screen.findByRole('button', { current: true });
    expect(selected.textContent).toContain('Ha in red');
    expect(screen.getByRole('complementary', { name: 'Controls of Ha in red' })).toBeInTheDocument();
    // Selecting a row writes it to the address, with the scope kept.
    await selectRow('Combined');
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('row')).toBe('"combined"'));
    const params = new URLSearchParams(router.state.location.search);
    expect([params.get('db'), params.get('project'), params.get('target'), params.get('revision')])
      .toEqual(['test', '1', '42', '3']);
    expect((screen.getByRole('combobox', { name: 'Palette' }) as HTMLSelectElement).value).toBe('SHO');
  });

  it('writes the newest revision to an address that names none', async () => {
    serve();
    const router = show('db=test&project=1');
    await screen.findByTestId('studio-picture-tree');
    expect(new URLSearchParams(router.state.location.search).get('revision')).toBe('3');
  });

  it('exports the saved revision in the chosen format and keeps it in the picture\'s exports', async () => {
    serve();
    const exports: unknown[] = [];
    server.use(http.post(`/api/db/test/studio-documents/${ID}/export`, async ({ request }) => {
      exports.push(await request.json());
      return ok({ state: 'ready', not_drawn: [], tools_unavailable: [], format: 'fits' });
    }));
    show();
    const block = await screen.findByRole('region', { name: 'Export' });
    fireEvent.change(within(block).getByRole('combobox', { name: 'Format' }), { target: { value: 'fits' } });
    expect(within(block).getByRole('checkbox', { name: 'Keep in this picture\'s exports' })).toBeChecked();
    fireEvent.click(within(block).getByRole('button', { name: 'Export' }));
    await waitFor(() => expect(exports).toEqual([{ revision: 3, format: 'fits', save_to_project: true }]));
    const download = await within(block).findByRole('link', { name: 'Download the export' });
    expect(download.getAttribute('href')).toContain(`/studio-documents/${ID}/export/file?format=fits&revision=3`);
  });

  it('posts the edits again when the render says the server has forgotten the draft', async () => {
    const asked = serve();
    server.use(http.get(`/api/db/test/studio-documents/${ID}/render/status`, ({ request }) => {
      const draft = new URL(request.url).searchParams.get('draft');
      asked.statuses.push(new URL(request.url).search);
      return draft && asked.edits.length === 1
        ? HttpResponse.json(
          { success: false, data: null, error: 'The server no longer has this draft. Post it again.' },
          { status: 404 },
        )
        : ok({ state: 'generating', not_drawn: [], tools_unavailable: [], stage: 'queued' });
    }));
    show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => {
      const src = screen.getByTestId('studio-picture-render').getAttribute('src')!;
      expect(src).toContain(`draft=${DRAFT_A}`);
    });
    // The image is refused and so is its status: the page posts the edits
    // from the saved revision and asks for the picture again.
    fireEvent.error(screen.getByTestId('studio-picture-render'));
    await waitFor(() => expect(asked.edits).toHaveLength(2));
    expect(asked.edits[1]).toEqual({
      base: { revision: 3 },
      commands: [{ command: 'set_layer_opacity', layer: HA_LAYER, opacity: 0.4 }],
    });
    await waitFor(() => {
      const src = screen.getByTestId('studio-picture-render').getAttribute('src')!;
      expect(new URL(src, 'http://localhost').searchParams.get('n')).toBe('1');
    });
  });

  it('shows an edit the server refuses and keeps the picture as it is', async () => {
    const asked = serve();
    show();
    await selectRow('Combined');
    fireEvent.change(screen.getByRole('combobox', { name: 'Recipe' }), { target: { value: 'Narrowband' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect((await screen.findByRole('alert')).textContent).toContain('Choose the recipe in PSF Studio.');
    expect(screen.queryByText('Unsaved changes')).toBeNull();
  });
});
