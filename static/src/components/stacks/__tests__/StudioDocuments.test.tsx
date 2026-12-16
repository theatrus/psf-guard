import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { __resetForTest } from '../../../hooks/previewPoll';
import { server } from '../../../test/msw-server';
import StudioDocuments from '../StudioDocuments';
import { groupByTarget } from '../studioDocumentGroups';
import type { StudioDocumentSummary } from '../../../api/types';

function wrapper() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={['/stacks?db=test&project=1&target=42']}>{children}</MemoryRouter>
      </QueryClientProvider>
    );
  };
}

const ok = <T,>(data: T) => HttpResponse.json({ success: true, data, error: null });

const iris: StudioDocumentSummary = {
  id: '0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0',
  name: 'Iris',
  project_id: 1,
  target_id: 42,
  revision: 3,
  saved_at: 1_795_825_165,
  saved_by: 'ana',
  saved_from: 'Observatory Mac',
  preview: 'b'.repeat(64),
  exports: [{
    sha256: 'a'.repeat(64), revision: 2, name: 'Iris.tif', format: 'tif',
    size: 154_744_939, saved_at: 1_795_825_194, saved_by: 'ana',
  }],
};

function show(canWrite: boolean) {
  server.use(http.get('/api/db/test/projects/1/targets', () => ok([{
    id: 42, name: 'NGC 7023', active: true, image_count: 1, accepted_count: 1,
    rejected_count: 0, has_files: true,
  }])));
  render(<StudioDocuments dbId="test" projectId={1} canWrite={canWrite} />, { wrapper: wrapper() });
}

afterEach(() => __resetForTest());

describe('StudioDocuments', () => {
  it('shows the uploaded preview until the server has rendered the picture', async () => {
    let state: 'generating' | 'ready' = 'generating';
    const polled: string[] = [];
    server.use(
      http.get('/api/db/test/studio-documents', () => ok([iris])),
      http.get('/api/db/test/studio-documents/:id/render/status', ({ request }) => {
        polled.push(new URL(request.url).search);
        return ok({
          state,
          not_drawn: state === 'ready' ? ['Noise reduction (not run)', 'Sharpening of Ha (not run)'] : [],
          tools_unavailable: state === 'ready' ? ['Noise reduction: NoiseXTerminator is not installed'] : [],
          revision: 3,
        });
      }),
    );
    show(false);
    // The server's render of the newest revision is asked for at once.
    const rendered = await screen.findByTestId('studio-server-render');
    expect(rendered.getAttribute('src')).toMatch(
      new RegExp(`/api/db/test/studio-documents/${iris.id}/render\\?revision=3&size=screen$`),
    );
    expect(rendered).not.toBeVisible();
    expect(screen.getByTestId('studio-uploaded-preview').getAttribute('src'))
      .toMatch(/\/studio-documents\/files\/b{64}$/);

    // The server answers 202 while it prepares and renders: the image
    // fails to load, and the shared poller follows the picture's status.
    fireEvent.error(rendered);
    await waitFor(() => expect(polled.length).toBeGreaterThan(0));
    expect(polled[0]).toBe('?revision=3&size=screen');
    expect(screen.getByTestId('studio-uploaded-preview')).toBeInTheDocument();
    expect(screen.queryByText(/Not drawn on the server/)).toBeNull();

    // Once it is rendered the image is loaded again and takes the place.
    state = 'ready';
    await waitFor(() => expect(screen.getByTestId('studio-server-render').getAttribute('src')).toMatch(/&v=1$/), {
      timeout: 3000,
    });
    fireEvent.load(screen.getByTestId('studio-server-render'));
    await waitFor(() => expect(screen.queryByTestId('studio-uploaded-preview')).toBeNull());
    expect(screen.getByTestId('studio-server-render')).toBeVisible();
    const note = await screen.findByText(
      'Not drawn on the server: Noise reduction (not run), Sharpening of Ha (not run)',
    );
    expect(note.getAttribute('title')).toBe('Noise reduction: NoiseXTerminator is not installed');
  });

  it('keeps the uploaded preview when the server cannot render the picture', async () => {
    server.use(
      http.get('/api/db/test/studio-documents', () => ok([iris, { ...iris, id: 'b'.repeat(36), preview: undefined }])),
      http.get('/api/db/test/studio-documents/:id/render/status', () => HttpResponse.json(
        { success: false, data: null, error: 'This picture records no channel stacks of this server' },
        { status: 409 },
      )),
    );
    show(false);
    const [first, second] = await screen.findAllByTestId('studio-server-render');
    // A 409 fails the image and every poll of its status: the uploaded
    // preview, or the empty frame, stays.
    fireEvent.error(first);
    fireEvent.error(second);
    expect(screen.getAllByTestId('studio-uploaded-preview')).toHaveLength(1);
    expect(document.querySelectorAll('.studio-document-no-preview')).toHaveLength(1);
    expect(screen.queryByText(/Not drawn on the server/)).toBeNull();
  });

  it('shows nothing under a picture the server rendered in full', async () => {
    server.use(
      http.get('/api/db/test/studio-documents', () => ok([iris])),
      http.get('/api/db/test/studio-documents/:id/render/status', () => ok({
        state: 'ready', not_drawn: [], tools_unavailable: [], revision: 3,
      })),
    );
    show(false);
    fireEvent.load(await screen.findByTestId('studio-server-render'));
    await waitFor(() => expect(screen.queryByTestId('studio-uploaded-preview')).toBeNull());
    expect(screen.queryByText(/Not drawn on the server/)).toBeNull();
  });

  it('words a save on a server without accounts by the computer it came from', async () => {
    server.use(http.get('/api/db/test/studio-documents', () => ok([
      { ...iris, saved_by: 'this computer', saved_from: 'Observatory Mac' },
    ])));
    show(false);
    expect(await screen.findByText(/Revision 3, saved from Observatory Mac on /)).toBeInTheDocument();
  });

  it('lists a document with its exports and opens it in PSF Studio', async () => {
    server.use(http.get('/api/db/test/studio-documents', () => ok([iris])));
    show(false);
    expect(await screen.findByText('Iris')).toBeInTheDocument();
    // The picture is listed under its target's heading.
    expect(await screen.findByRole('heading', { name: 'NGC 7023' })).toBeInTheDocument();
    expect(await screen.findByText(/^Revision 3, saved by ana from Observatory Mac on /)).toBeInTheDocument();
    const exported = screen.getByRole('link', { name: 'Iris.tif' });
    expect(exported.getAttribute('href')).toMatch(/\/api\/db\/test\/studio-documents\/files\/a{64}$/);
    expect(screen.getByText('148 MB, from revision 2')).toBeInTheDocument();
    const open = screen.getByRole('link', { name: 'Open in PSF Studio' });
    expect(open.getAttribute('href')).toContain(`&document=${iris.id}`);
    // A viewer neither deletes nor saves setups.
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Save as a Color setup' })).toBeNull();
  });

  it('groups the pictures by target in the project\'s order, the newest save first', async () => {
    const targets = [{ id: 7, name: 'M 31' }, { id: 42, name: 'NGC 7023' }];
    const older = { ...iris, id: 'older', name: 'Iris, first try', saved_at: iris.saved_at - 600 };
    const andromeda = { ...iris, id: 'm31', name: 'Andromeda', target_id: 7 };
    const loose = { ...iris, id: 'loose', name: 'From files', target_id: undefined };
    const groups = groupByTarget([older, loose, iris, andromeda], targets);
    expect(groups.map((group) => group.target)).toEqual(['M 31', 'NGC 7023', null]);
    expect(groups[1].documents.map((document) => document.name)).toEqual(['Iris', 'Iris, first try']);
    expect(groups[2].documents.map((document) => document.name)).toEqual(['From files']);
    // A mosaic's pictures are listed under Mosaic, first: the server lists
    // a mosaic under the project's id with a minus sign.
    const mosaic = { ...iris, id: 'mosaic', name: 'Whole field', target_id: -1 };
    const withMosaic = groupByTarget([iris, mosaic], targets, 1);
    expect(withMosaic.map((group) => group.target)).toEqual(['Mosaic', 'NGC 7023']);
  });

  it('lists only the scoped target\'s pictures, and names a group with no target', async () => {
    const loose = { ...iris, id: '1a0e0ac0-d7a0-4a79-b361-9ef7086ac5b1', name: 'From files', target_id: undefined };
    server.use(http.get('/api/db/test/studio-documents', () => ok([iris, loose])));
    show(false);
    expect(await screen.findByRole('heading', { name: 'NGC 7023' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Pictures with no target in this project' })).toBeInTheDocument();
    expect(screen.getByText('From files')).toBeInTheDocument();
  });

  it('lists only the pictures of the target the page is scoped to', async () => {
    const loose = { ...iris, id: '1a0e0ac0-d7a0-4a79-b361-9ef7086ac5b1', name: 'From files', target_id: undefined };
    server.use(http.get('/api/db/test/studio-documents', () => ok([iris, loose])));
    server.use(http.get('/api/db/test/projects/1/targets', () => ok([{
      id: 42, name: 'NGC 7023', active: true, image_count: 1, accepted_count: 1,
      rejected_count: 0, has_files: true,
    }])));
    render(<StudioDocuments dbId="test" projectId={1} canWrite={false} targetId={42} />, { wrapper: wrapper() });
    expect(await screen.findByText('Iris')).toBeInTheDocument();
    expect(screen.queryByText('From files')).toBeNull();
  });

  it('links each picture to its page, with the scope the list has and the picture\'s revision', async () => {
    server.use(http.get('/api/db/test/studio-documents', () => ok([iris])));
    show(false);
    const link = await screen.findByRole('link', { name: 'Open in PSF Guard' });
    expect(link.getAttribute('href')).toBe(
      `/studio-picture/${iris.id}?db=test&project=1&target=42&revision=3`,
    );
  });

  it('shows a name made from a hash as Untitled picture, and an editor renames it', async () => {
    const hashed = { ...iris, name: `${'bc9172'.repeat(10)}ab (copy)` };
    let listed = [hashed];
    const renamed: string[] = [];
    server.use(
      http.get('/api/db/test/studio-documents', () => ok(listed)),
      http.patch('/api/db/test/studio-documents/:id', async ({ request }) => {
        const { name } = (await request.json()) as { name: string };
        renamed.push(name);
        listed = [{ ...hashed, name }];
        return ok(listed[0]);
      }),
    );
    show(true);
    expect(await screen.findByText('Untitled picture')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Rename' }));
    const field = screen.getByLabelText('Name');
    expect(field).toHaveValue('');
    fireEvent.change(field, { target: { value: '  Iris, final  ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Rename' }));
    expect(await screen.findByText('Iris, final')).toBeInTheDocument();
    expect(renamed).toEqual(['Iris, final']);
  });

  it('offers no Rename to a viewer', async () => {
    server.use(http.get('/api/db/test/studio-documents', () => ok([iris])));
    show(false);
    expect(await screen.findByText('Iris')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Rename' })).toBeNull();
  });

  it('deletes a document after the confirmation names what goes', async () => {
    let documents = [iris];
    let deleted = '';
    server.use(
      http.get('/api/db/test/studio-documents', () => ok(documents)),
      http.delete('/api/db/test/studio-documents/:id', ({ params }) => {
        deleted = String(params.id);
        documents = [];
        return ok(null);
      }),
    );
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true);
    show(true);
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    expect(confirm.mock.calls[0][0]).toMatch(/“Iris” and its saved revisions, and its 1 export\?/);
    expect(confirm.mock.calls[0][0]).toMatch(/cannot be undone/);
    await waitFor(() => expect(deleted).toBe(iris.id));
    await waitFor(() => expect(screen.queryByText('Iris')).toBeNull());
    confirm.mockRestore();
  });

  it('saves a document as a Color setup, or explains why it cannot', async () => {
    let saved: unknown = null;
    let convertible = true;
    server.use(
      http.get('/api/db/test/studio-documents', () => ok([iris])),
      http.get('/api/db/test/studio-documents/:id/processing', () => (convertible
        ? ok({ background_extraction: null })
        : HttpResponse.json(
          { success: false, data: null, error: 'This document cannot be a Color processing setup: a layer mask' },
          { status: 400 },
        ))),
      http.post('/api/processing-setups', async ({ request }) => {
        saved = await request.json();
        return ok({ name: 'Iris look', kind: 'color', settings: {}, created_unix_seconds: 1, updated_unix_seconds: 1 });
      }),
    );
    show(true);
    fireEvent.click(await screen.findByRole('button', { name: 'Save as a Color setup' }));
    fireEvent.change(screen.getByLabelText('Setup name'), { target: { value: 'Iris look' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save setup' }));
    expect(await screen.findByText('Saved as the Color setup “Iris look”.')).toBeInTheDocument();
    expect(saved).toEqual({ name: 'Iris look', kind: 'color', settings: { background_extraction: null } });

    convertible = false;
    fireEvent.click(screen.getByRole('button', { name: 'Save as a Color setup' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save setup' }));
    expect(await screen.findByText(/cannot be a Color processing setup: a layer mask/)).toBeInTheDocument();
  });
});
