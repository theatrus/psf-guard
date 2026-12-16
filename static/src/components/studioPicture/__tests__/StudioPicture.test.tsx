import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { createMemoryRouter, RouterProvider } from 'react-router-dom';
import { afterEach, describe, expect, it } from 'vitest';
import { formatSliderValue, stepControl } from '../../../api/stepControls';
import type { ChoiceControl, SliderControl } from '../../../api/stepControls';
import type {
  StudioEditCommand,
  StudioPictureTree,
  StudioTreeRow,
} from '../../../api/types';
import { AccessContext } from '../../../auth/access';
import type { AccessContextValue } from '../../../auth/access';
import { __resetForTest } from '../../../hooks/previewPoll';
import { server } from '../../../test/msw-server';
import StudioPicture from '../StudioPicture';

const ID = '0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0';
const TONE = '11111111-1111-4111-8111-111111111111';
const TONE_LAYER = '22222222-2222-4222-8222-222222222222';
const HA_LAYER = '33333333-3333-4333-8333-333333333333';
const STRETCH = '44444444-4444-4444-8444-444444444444';
const FIT = '55555555-5555-4555-8555-555555555555';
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
    partial_recipes: [
      {
        name: 'Hydrogen as luminance',
        help: 'Uses hydrogen for most of the brightness and detail.',
        changes: [
          { text: 'Adds the part Luminance from Ha above the part Nebula.', replaces: false },
          { text: 'Removes the part Stars with its layers.', replaces: true },
        ],
      },
      { name: 'Synthetic luminance', help: 'Adds Ha, OIII and SII together.', changes: [] },
    ],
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
            { id: 'core_compression/scale', value: 8 },
          ],
          removable: false,
          in_studio: [],
        },
      }),
      row({
        row: { input_step: { channel: 'ha', step: FIT } },
        section: 'inputs',
        name: 'Linear fit',
        words: 'SII, Ha, OIII',
        place: { input: { channel: 'ha', after: FIT } },
        depth: 1,
        input: 'ha',
        on: true,
        edit: {
          step: FIT,
          operation: 'Linear fit',
          // The server offers the inputs of the step's group alone.
          controls: [{ id: 'reference', value: 'ha', choices: ['sii', 'ha', 'oiii'] }],
          removable: false,
          in_studio: [],
        },
      }),
      row({
        row: { input_stack: 'ha' },
        section: 'inputs',
        name: 'Stack',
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

interface Served {
  save?: 'conflict';
  firstEdit?: 404;
  /** The newest revision the server has, when it is not revision 3. */
  newest?: number;
  /** An edit, or a save, is answered once this resolves. */
  holdEdit?: Promise<void>;
  holdSave?: Promise<void>;
}

/** A promise a test resolves when the server should answer. */
function held(): { promise: Promise<void>; release: () => void } {
  let release = () => {};
  const promise = new Promise<void>((resolve) => { release = resolve; });
  return { promise, release };
}

const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** A server with the picture at revision 3. An edit answers a draft whose
 *  tree has the last exposure and opacity set. */
function serve(options: Served = {}): Asked {
  const asked: Asked = { edits: [], saves: [], statuses: [] };
  let forget = options.firstEdit === 404;
  // A draft is named by what it holds: the same edits make the same draft.
  const drafts = new Map<string, StudioEditCommand[]>();
  const draftOf = (commands: StudioEditCommand[]) => {
    const held = JSON.stringify(commands);
    for (const [name, of] of drafts) if (JSON.stringify(of) === held) return name;
    const name = [DRAFT_A, DRAFT_B][drafts.size] ?? String(drafts.size).repeat(64);
    drafts.set(name, commands);
    return name;
  };
  server.use(
    http.get(`/api/db/test/studio-documents/${ID}/tree`, ({ request }) => {
      const revision = new URL(request.url).searchParams.get('revision');
      // A refused save found revision 4: the server has it from then on.
      const newest = options.newest ?? (options.save === 'conflict' && asked.saves.length > 0 ? 4 : 3);
      return ok(tree({ revision: revision ? Number(revision) : newest }));
    }),
    http.post(`/api/db/test/studio-documents/${ID}/edit`, async ({ request }) => {
      const body = await request.json() as { base: { draft?: string }; commands: StudioEditCommand[] };
      asked.edits.push(body);
      await options.holdEdit;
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
      const draft = draftOf([...(body.base.draft ? drafts.get(body.base.draft) ?? [] : []), ...body.commands]);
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
      await options.holdSave;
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

const READ_ONLY: AccessContextValue = {
  status: { authentication_required: true, authenticated: true, role: 'read_only', can_compute: false },
  canWrite: false,
  canCompute: false,
  logout: async () => undefined,
};

function show(search = `db=test&project=1&target=42&revision=3`, access?: AccessContextValue) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const router = createMemoryRouter(
    [
      { path: '/studio-picture/:documentId', element: <StudioPicture /> },
      { path: '/stacks', element: <p>Stacks page</p> },
    ],
    { initialEntries: [`/studio-picture/${ID}?${search}`] },
  );
  const page = (
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  );
  render(access ? <AccessContext.Provider value={access}>{page}</AccessContext.Provider> : page);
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
    expect(rowNames()).toEqual(['Final picture', 'Tone and color', 'Ha in red', 'Ha']);
    const headings = screen.getAllByRole('heading', { level: 3 }).map((heading) => heading.textContent);
    expect(headings.slice(0, 3)).toEqual(['Picture', 'Layers', 'Inputs']);

    // An input's steps and its stack are listed once its row is opened,
    // the stack last.
    fireEvent.click(screen.getByRole('button', { name: 'Show the steps of Ha' }));
    expect(rowNames()).toEqual([
      'Final picture', 'Tone and color', 'Ha in red', 'Ha', 'Stretch', 'Linear fit', 'Stack',
    ]);
    expect(screen.getByText('Tool not run: the server runs it before it renders the picture.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Hide the steps of Ha' }));
    expect(rowNames()).toHaveLength(4);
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

  it('offers a choice only the values the server lists for the row', async () => {
    const asked = serve();
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Show the steps of Ha' }));
    await selectRow('Linear fit');
    const controls = screen.getByRole('complementary', { name: 'Controls of Linear fit' });
    const fitTo = within(controls).getByRole('combobox', { name: 'Fit to' }) as HTMLSelectElement;
    expect(fitTo.value).toBe('ha');
    // The schema has R, G and B as well, for a fit of those inputs.
    expect((stepControl('Linear fit', 'reference') as ChoiceControl).choices).toHaveLength(6);
    expect(within(fitTo).getAllByRole('option').map((option) => option.textContent)).toEqual(['SII', 'Ha', 'OIII']);
    fireEvent.change(fitTo, { target: { value: 'oiii' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(asked.edits[0].commands).toEqual([
      { command: 'set_step_setting', step: FIT, path: 'reference', value: 'oiii' },
    ]);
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
    expect(await screen.findByText('Rendering, 40%')).toBeInTheDocument();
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
    const dialog = screen.getByRole('dialog');
    expect(dialog.textContent).toContain('The picture returns to revision 3.');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Keep editing' }));
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Discard changes' }));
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
    const dialog = await screen.findByRole('dialog');
    expect(dialog.textContent).toContain('Revision 4 was saved by grace from Dome PC');
    expect(dialog.textContent).toContain('Your changes are not saved.');
    // The changes stay until the person chooses.
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Open revision 4' }));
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
    await selectRow('Final picture');
    expect(screen.queryByRole('dialog')).toBeNull();

    await act(async () => { void router.navigate('/stacks?db=test&project=1'); });
    const dialog = await screen.findByRole('dialog');
    expect(dialog.textContent).toContain('Leave with unsaved changes to this picture?');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Stay' }));
    expect(router.state.location.pathname).toBe(`/studio-picture/${ID}`);
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();

    await act(async () => { void router.navigate('/stacks?db=test&project=1'); });
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Leave without saving' }));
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
    await selectRow('Final picture');
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('row')).toBe('"final"'));
    const params = new URLSearchParams(router.state.location.search);
    expect([params.get('db'), params.get('project'), params.get('target'), params.get('revision')])
      .toEqual(['test', '1', '42', '3']);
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
    await screen.findByTestId('studio-picture-tree');
    fireEvent.click(screen.getByRole('button', { name: 'Recipe' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Narrowband' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Use this recipe' }));
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect((await screen.findByRole('alert')).textContent).toContain('Choose the recipe in PSF Studio.');
    expect(screen.queryByText('Unsaved changes')).toBeNull();
  });
  it('does not bring an edit back when its answer arrives after Discard changes', async () => {
    const gate = held();
    const asked = serve({ holdEdit: gate.promise });
    show();
    await selectRow('Ha in red');
    fireEvent.click(screen.getByRole('switch', { name: 'Show Ha in red' }));
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();

    // The edit is still on its way when the person discards.
    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Discard changes' }));
    await waitFor(() => expect(screen.queryByText('Unsaved changes')).toBeNull());

    gate.release();
    await act(() => pause(50));
    expect(screen.queryByText('Unsaved changes')).toBeNull();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    const src = screen.getByTestId('studio-picture-render').getAttribute('src')!;
    expect(new URL(src, 'http://localhost').searchParams.get('revision')).toBe('3');

    // An edit made after the discard starts from the saved revision.
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    await waitFor(() => expect(asked.edits).toHaveLength(2));
    expect(asked.edits[1]).toEqual({
      base: { revision: 3 },
      commands: [{ command: 'set_layer_blend', layer: HA_LAYER, blend: 'add' }],
    });
  });

  it('disables the controls and the tree\'s switches while a save is on its way', async () => {
    const gate = held();
    const asked = serve({ holdSave: gate.promise });
    const router = show();
    await selectRow('Ha in red');
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled());
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(asked.saves).toHaveLength(1));

    // Nothing can be changed that the save would leave out.
    expect(slider(/^Opacity/)).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Blend' })).toBeDisabled();
    for (const toggle of screen.getAllByRole('switch')) expect(toggle).toBeDisabled();

    gate.release();
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('revision')).toBe('4'));
    await waitFor(() => expect(slider(/^Opacity/)).toBeEnabled());
    expect(asked.edits).toHaveLength(1);
  });

  it('moves a slider that goes by ratio with the arrow keys, and says its value', async () => {
    const asked = serve();
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Show the steps of Ha' }));
    await selectRow('Stretch');
    const control = stepControl('Stretch', 'core_compression/scale') as SliderControl;
    const size = slider(new RegExp(`^${control.label}`));
    // A screen reader reads the value, not the thumb's place on the track.
    expect(size.getAttribute('aria-valuetext')).toBe(formatSliderValue(control, 8));
    const seen = [size.getAttribute('aria-valuetext')];
    for (let press = 0; press < 5; press += 1) {
      fireEvent.keyDown(size, { key: 'ArrowRight' });
      seen.push(size.getAttribute('aria-valuetext'));
    }
    expect(seen).toEqual(['8 px', '9 px', '10 px', '11 px', '12 px', '13 px']);
    fireEvent.keyDown(size, { key: 'ArrowDown' });
    expect(size.getAttribute('aria-valuetext')).toBe('12 px');
    fireEvent.keyDown(size, { key: 'End' });
    expect(size.getAttribute('aria-valuetext')).toBe('256 px');
    fireEvent.keyDown(size, { key: 'Home' });
    expect(size.getAttribute('aria-valuetext')).toBe('1 px');
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(asked.edits[0].commands).toEqual([
      { command: 'set_step_setting', step: STRETCH, path: control.path, value: 1 },
    ]);
    // A slider that moves evenly says its value too.
    await selectRow('Ha in red');
    expect(slider(/^Opacity/).getAttribute('aria-valuetext')).toBe('100%');
  });

  it('keeps an input open or folded as its arrow was left, whatever row is selected', async () => {
    serve();
    const key = JSON.stringify({ input_step: { channel: 'ha', step: STRETCH } });
    show(`db=test&project=1&target=42&revision=3&row=${encodeURIComponent(key)}`);
    // The address names a step of Ha: Ha opens with it.
    await screen.findByTestId('studio-picture-tree');
    expect(rowNames()).toContain('Stretch');
    // Selecting a row outside Ha leaves Ha open, so no row moves.
    await selectRow('Final picture');
    await screen.findByRole('complementary', { name: 'Controls of Final picture' });
    expect(rowNames()).toContain('Stretch');

    // The arrow folds Ha while one of its steps is selected.
    await selectRow('Stretch');
    const fold = screen.getByRole('button', { name: 'Hide the steps of Ha' });
    expect(fold).toHaveAttribute('aria-expanded', 'true');
    fireEvent.click(fold);
    expect(rowNames()).not.toContain('Stretch');
    expect(screen.getByRole('button', { name: 'Show the steps of Ha' })).toHaveAttribute('aria-expanded', 'false');
    expect(screen.getByRole('complementary', { name: 'Controls of Stretch' })).toBeInTheDocument();
  });

  it('says a newer revision exists, and that Save is not available while it does', async () => {
    const asked = serve({ newest: 4 });
    const router = show();
    await selectRow('Ha in red');
    const notice = await screen.findByText(/^Revision 4 is newer/);
    expect(notice.textContent).not.toContain('Save');
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => expect(screen.getByText('Unsaved changes')).toBeInTheDocument());
    // The server refuses a save that starts from revision 3: the page says
    // so and does not offer one.
    const save = screen.getByRole('button', { name: 'Save' });
    expect(save).toBeDisabled();
    expect(save.getAttribute('title')).toBe(
      'Save is not available: revision 4 is newer than revision 3, which this page shows.',
    );
    expect(screen.getByText(/^Revision 4 is newer/).textContent).toContain(
      'Your changes cannot be saved, because they started from revision 3. Opening revision 4 discards them.',
    );
    fireEvent.click(screen.getByRole('button', { name: 'Open revision 4' }));
    await waitFor(() => expect(new URLSearchParams(router.state.location.search).get('revision')).toBe('4'));
    expect(asked.saves).toEqual([]);
  });

  it('shows the newer revision at once after a refused save and Keep editing', async () => {
    const asked = serve({ save: 'conflict' });
    show();
    await selectRow('Ha in red');
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled());
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(screen.getByRole('button', { name: 'Save' }).getAttribute('title')).toBe(
      'Saves the picture as revision 4. Earlier revisions are kept.',
    );
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    const dialog = await screen.findByRole('dialog');
    // The dialog takes the keyboard.
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    fireEvent.click(within(dialog).getByRole('button', { name: 'Keep editing' }));
    expect(await screen.findByText(/^Revision 4 is newer/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    expect(screen.getByText('Unsaved changes')).toBeInTheDocument();
  });

  it('shows a read-only account the page with its controls disabled and no export', async () => {
    const asked = serve();
    show(undefined, READ_ONLY);
    await selectRow('Ha in red');
    expect(slider(/^Opacity/)).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Blend' })).toBeDisabled();
    for (const toggle of screen.getAllByRole('switch')) expect(toggle).toBeDisabled();
    expect(screen.queryByRole('region', { name: 'Export' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Discard changes' })).toBeNull();
    await selectRow('Final picture');
    expect(screen.queryByRole('button', { name: 'Add step' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Recipe' })).toBeNull();
    expect(asked.edits).toEqual([]);
  });

  it('offers only the recipes the server lists, and marks the one the picture uses', async () => {
    serve();
    show();
    await screen.findByTestId('studio-picture-tree');
    fireEvent.click(screen.getByRole('button', { name: 'Recipe' }));
    const list = within(screen.getByRole('dialog')).getByText('Narrowband').closest('.studio-picture-recipes');
    const offered = within(list as HTMLElement).getAllByRole('button');
    expect(offered).toHaveLength(1);
    expect(offered[0]).toHaveAccessibleName('Narrowband');
    expect(offered[0]).toHaveAccessibleDescription('The narrowband inputs through a palette.');
    expect(offered[0].textContent).toContain('In use');
  });

  it('changes the picture only after a recipe is clicked and confirmed', async () => {
    const asked = serve();
    show();
    await screen.findByTestId('studio-picture-tree');
    fireEvent.click(screen.getByRole('button', { name: 'Recipe' }));
    const dialog = within(screen.getByRole('dialog'));
    const use = dialog.getByRole('button', { name: 'Use this recipe' });
    expect(use).toBeDisabled();

    const recipe = dialog.getByRole('button', { name: 'Narrowband' });
    expect(recipe).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(recipe);
    expect(recipe).toHaveAttribute('aria-pressed', 'true');
    expect(dialog.getByRole('status').textContent).toContain('Use the recipe Narrowband?');
    expect(asked.edits).toEqual([]);

    fireEvent.click(use);
    await waitFor(() => expect(asked.edits).toHaveLength(1));
  });

  it('lists a partial recipe\'s changes, and makes them only after Make these changes', async () => {
    const asked = serve();
    show();
    await screen.findByTestId('studio-picture-tree');
    fireEvent.click(screen.getByRole('button', { name: 'Recipe' }));
    const dialog = within(screen.getByRole('dialog'));
    expect(dialog.getByRole('heading', { name: 'Start again from a recipe' })).toBeInTheDocument();
    expect(dialog.getByRole('heading', { name: 'Add to this picture' })).toBeInTheDocument();

    // One the picture already has cannot be chosen.
    const has = dialog.getByRole('button', { name: 'Synthetic luminance' });
    expect(has).toBeDisabled();
    expect(has.textContent).toContain('In the picture');

    const partial = dialog.getByRole('button', { name: 'Hydrogen as luminance' });
    expect(partial).toHaveAccessibleDescription('Uses hydrogen for most of the brightness and detail.');
    fireEvent.click(partial);
    expect(partial).toHaveAttribute('aria-pressed', 'true');
    const question = dialog.getByRole('status');
    expect(question.textContent).toContain('Add Hydrogen as luminance to this picture?');
    const changes = within(question).getAllByRole('listitem');
    expect(changes.map((change) => change.textContent)).toEqual([
      'Adds the part Luminance from Ha above the part Nebula.',
      'Removes the part Stars with its layers.',
    ]);
    expect(changes[0]).not.toHaveClass('studio-picture-recipe-replaces');
    expect(changes[1]).toHaveClass('studio-picture-recipe-replaces');
    expect(question.textContent).toContain('The changes in bold remove or replace something in the picture.');
    expect(question.textContent).toContain('Everything else stays.');
    expect(asked.edits).toEqual([]);

    fireEvent.click(dialog.getByRole('button', { name: 'Make these changes' }));
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    expect(asked.edits[0].commands).toEqual([{ command: 'choose_recipe', name: 'Hydrogen as luminance' }]);
  });

  it('closes the recipe dialog on Cancel without changing the picture', async () => {
    const asked = serve();
    show();
    await screen.findByTestId('studio-picture-tree');
    fireEvent.click(screen.getByRole('button', { name: 'Recipe' }));
    const dialog = within(screen.getByRole('dialog'));
    fireEvent.click(dialog.getByRole('button', { name: 'Narrowband' }));
    fireEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(asked.edits).toEqual([]);
  });

  it('shows the render\'s error, and posts nothing again, when the draft is not forgotten', async () => {
    const asked = serve();
    server.use(http.get(`/api/db/test/studio-documents/${ID}/render/status`, () => HttpResponse.json(
      { success: false, data: null, error: 'The channel stack of Ha is no longer on the server.' },
      { status: 409 },
    )));
    show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => {
      expect(screen.getByTestId('studio-picture-render').getAttribute('src')).toContain(`draft=${DRAFT_A}`);
    });
    fireEvent.error(screen.getByTestId('studio-picture-render'));
    expect((await screen.findByRole('alert')).textContent).toBe('The channel stack of Ha is no longer on the server.');
    await act(() => pause(50));
    expect(asked.edits).toHaveLength(1);
  });

  it('never shows the server\'s words for a forgotten draft', async () => {
    const asked = serve();
    // The draft stays forgotten: posting it again does not bring it back.
    server.use(http.get(`/api/db/test/studio-documents/${ID}/render/status`, () => HttpResponse.json(
      { success: false, data: null, error: 'The server no longer has this draft. Post it again.' },
      { status: 404 },
    )));
    show();
    await selectRow('Ha in red');
    fireEvent.change(slider(/^Opacity/), { target: { value: '0.4' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    await waitFor(() => {
      expect(screen.getByTestId('studio-picture-render').getAttribute('src')).toContain(`draft=${DRAFT_A}`);
    });
    fireEvent.error(screen.getByTestId('studio-picture-render'));
    await waitFor(() => expect(asked.edits).toHaveLength(2));
    await waitFor(() => {
      expect(screen.getByTestId('studio-picture-render').getAttribute('src')).toContain('n=1');
    });
    fireEvent.error(screen.getByTestId('studio-picture-render'));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'The server could not render the picture with your changes. Change a control to try again.',
    );
    expect(screen.queryByText(/Post it again/)).toBeNull();
  });

  it('says a link without a picture does not identify one', () => {
    serve();
    const queryClient = new QueryClient();
    const router = createMemoryRouter(
      [{ path: '/studio-picture/:documentId', element: <StudioPicture /> }],
      { initialEntries: [`/studio-picture/${ID}`] },
    );
    render(<QueryClientProvider client={queryClient}><RouterProvider router={router} /></QueryClientProvider>);
    expect(screen.getByRole('alert').textContent).toBe(
      'This link does not identify a picture. Open a picture from a project\'s PSF Studio documents, under Stacks.',
    );
  });
});

describe('StudioPicture export', () => {
  const exportUrl = `/api/db/test/studio-documents/${ID}/export`;
  const status = (state: string, more: object = {}) =>
    ({ state, not_drawn: [], tools_unavailable: [], format: 'tiff', ...more });

  it('stops asking, and offers Export again, when the export\'s status is refused', async () => {
    serve();
    let polls = 0;
    const asked: (string | null)[] = [];
    server.use(
      http.post(exportUrl, () => ok(status('generating', { stage: 'queued' }))),
      http.get(exportUrl, ({ request }) => {
        polls += 1;
        // The status is asked for as the export was started: kept.
        asked.push(new URL(request.url).searchParams.get('save_to_project'));
        return HttpResponse.json({ success: false, data: null, error: 'Sign in to continue.' }, { status: 401 });
      }),
    );
    show();
    const block = await screen.findByRole('region', { name: 'Export' });
    fireEvent.click(within(block).getByRole('button', { name: 'Export' }));
    expect(await within(block).findByRole('button', { name: 'Exporting…' })).toBeDisabled();
    // A queued export is queued, not waiting.
    expect(await within(block).findByText('Queued')).toBeInTheDocument();
    expect((await within(block).findByRole('alert', undefined, { timeout: 3000 })).textContent)
      .toContain('Sign in to continue.');
    expect(within(block).getByRole('button', { name: 'Export' })).toBeEnabled();
    expect(asked).toEqual(['true']);
    await act(() => pause(1300));
    expect(polls).toBe(1);
  });

  it('posts the edits again and starts the export again when the server has forgotten the draft', async () => {
    const asked = serve();
    const started: unknown[] = [];
    let polls = 0;
    server.use(
      http.post(exportUrl, async ({ request }) => {
        started.push(await request.json());
        return ok(status(started.length === 1 ? 'generating' : 'ready'));
      }),
      http.get(exportUrl, () => {
        polls += 1;
        return HttpResponse.json(
          { success: false, data: null, error: 'The server no longer has this draft. Post it again.' },
          { status: 404 },
        );
      }),
    );
    show();
    await selectRow('Ha in red');
    fireEvent.change(screen.getByRole('combobox', { name: 'Blend' }), { target: { value: 'add' } });
    await waitFor(() => expect(asked.edits).toHaveLength(1));
    const block = screen.getByRole('region', { name: 'Export' });
    await waitFor(() => expect(within(block).getByRole('checkbox')).toBeDisabled());
    fireEvent.click(within(block).getByRole('button', { name: 'Export' }));
    await waitFor(() => expect(asked.edits).toHaveLength(2), { timeout: 3000 });
    expect(asked.edits[1]).toEqual({
      base: { revision: 3 },
      commands: [{ command: 'set_layer_blend', layer: HA_LAYER, blend: 'add' }],
    });
    await waitFor(() => expect(started).toHaveLength(2));
    expect(await within(block).findByRole('link', { name: 'Download the export' })).toBeInTheDocument();
    expect(polls).toBe(1);
    expect(screen.queryByText(/Post it again/)).toBeNull();
  });

  it('says where the export was kept as it was started, not as the box now stands', async () => {
    serve();
    server.use(http.post(exportUrl, () => ok(status('ready'))));
    show();
    const block = await screen.findByRole('region', { name: 'Export' });
    fireEvent.click(within(block).getByRole('button', { name: 'Export' }));
    await within(block).findByRole('link', { name: 'Download the export' });
    expect(block.textContent).toContain('It is also kept in this picture\'s exports.');
    fireEvent.click(within(block).getByRole('checkbox', { name: 'Keep in this picture\'s exports' }));
    expect(block.textContent).toContain('It is also kept in this picture\'s exports.');
  });

  it('drops the answer of an export started for another format', async () => {
    serve();
    const gate = held();
    server.use(http.post(exportUrl, async () => {
      await gate.promise;
      return ok(status('ready'));
    }));
    show();
    const block = await screen.findByRole('region', { name: 'Export' });
    fireEvent.click(within(block).getByRole('button', { name: 'Export' }));
    fireEvent.change(within(block).getByRole('combobox', { name: 'Format' }), { target: { value: 'fits' } });
    gate.release();
    await act(() => pause(50));
    // The file written is a TIFF: no link offers it as FITS.
    expect(within(block).queryByRole('link', { name: 'Download the export' })).toBeNull();
    expect(within(block).getByRole('button', { name: 'Export' })).toBeEnabled();
  });
});
