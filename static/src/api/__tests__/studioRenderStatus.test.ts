import { describe, expect, it } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '../../test/msw-server';
import { apiClient } from '../client';

const FIRST = 'a'.repeat(36);
const SECOND = 'b'.repeat(36);
const DRAFT = 'c'.repeat(64);

describe('PSF Studio pictures in the generation-status poll', () => {
  it('asks for every picture in one request, and reads the answers in order', async () => {
    const bodies: unknown[] = [];
    let single = 0;
    server.use(
      http.post('/api/db/test/studio-documents/render/generation-status', async ({ request }) => {
        bodies.push(await request.json());
        return HttpResponse.json({ success: true, error: null, data: { statuses: [
          { state: 'generating', stage: 'rendering', detail: 'Ha', percent: 40 },
          { state: 'error', error: 'The server no longer has this draft.', refused: 404, missing: 'draft' },
          { state: 'ready' },
          { state: 'error', error: 'Stopped before the picture was rendered.' },
        ] } });
      }),
      http.get('/api/db/test/studio-documents/:id/render/status', () => {
        single += 1;
        return HttpResponse.json({ success: true, error: null, data: { state: 'ready' } });
      }),
      http.post('/api/db/test/images/generation-status', () =>
        HttpResponse.json({ data: { statuses: [{ state: 'ready' }] } })),
    );

    const statuses = await apiClient.getGenerationStatus('test', [
      { kind: 'studio_render', documentId: FIRST, revision: 3, size: 'screen' },
      { kind: 'preview', imageId: 7, size: 'screen' },
      { kind: 'studio_render', documentId: FIRST, draft: DRAFT, place: '{"layer":"l1"}', size: 'large' },
      { kind: 'studio_render', documentId: SECOND, revision: 1, place: '"combined"', size: 'screen' },
      { kind: 'studio_render', documentId: SECOND, revision: 2, size: 'screen' },
    ]);

    expect(bodies).toEqual([{ requests: [
      { document_id: FIRST, revision: 3, size: 'screen' },
      { document_id: FIRST, draft: DRAFT, place: '{"layer":"l1"}', size: 'large' },
      { document_id: SECOND, revision: 1, place: '"combined"', size: 'screen' },
      { document_id: SECOND, revision: 2, size: 'screen' },
    ] }]);
    expect(single).toBe(0);
    expect(statuses).toEqual([
      { state: 'generating', error: undefined, progress: { stage: 'rendering', detail: 'Ha', percent: 40 } },
      { state: 'ready' },
      // A refusal carries the HTTP status the picture's own route answers.
      { state: 'error', error: 'The server no longer has this draft.', refused: 404 },
      { state: 'ready', error: undefined, progress: { stage: undefined, detail: undefined, percent: undefined } },
      {
        state: 'error',
        error: 'Stopped before the picture was rendered.',
        progress: { stage: undefined, detail: undefined, percent: undefined },
      },
    ]);
  });

  it('sends no request when the batch has no picture', async () => {
    let asked = 0;
    server.use(
      http.post('/api/db/test/studio-documents/render/generation-status', () => {
        asked += 1;
        return HttpResponse.json({ success: true, error: null, data: { statuses: [] } });
      }),
      http.post('/api/db/test/images/generation-status', () =>
        HttpResponse.json({ data: { statuses: [{ state: 'ready' }] } })),
    );
    await apiClient.getGenerationStatus('test', [{ kind: 'preview', imageId: 7, size: 'screen' }]);
    expect(asked).toBe(0);
  });

  it('reads the pictures as still generating when the request fails, and keeps the other answers', async () => {
    server.use(
      http.post('/api/db/test/studio-documents/render/generation-status', () =>
        HttpResponse.json({ success: false, data: null, error: 'busy' }, { status: 503 })),
      http.post('/api/db/test/images/generation-status', () =>
        HttpResponse.json({ data: { statuses: [{ state: 'ready' }] } })),
    );
    const statuses = await apiClient.getGenerationStatus('test', [
      { kind: 'studio_render', documentId: FIRST, revision: 3, size: 'screen' },
      { kind: 'preview', imageId: 7, size: 'screen' },
    ]);
    expect(statuses).toEqual([{ state: 'generating' }, { state: 'ready' }]);
  });

  it('answers through the status route of each picture in tests that give one', async () => {
    // The default handler of the batch route asks each picture's own
    // status route, so a test of a page gives a picture's status there.
    server.use(http.get('/api/db/test/studio-documents/:id/render/status', ({ params, request }) =>
      params.id === FIRST
        ? HttpResponse.json({ success: true, error: null, data: {
          state: 'generating', not_drawn: [], tools_unavailable: [], stage: 'queued',
        } })
        : HttpResponse.json(
          { success: false, data: null, error: `no ${new URL(request.url).searchParams.get('draft')}` },
          { status: 404 },
        )));
    const statuses = await apiClient.getGenerationStatus('test', [
      { kind: 'studio_render', documentId: FIRST, revision: 3, size: 'screen' },
      { kind: 'studio_render', documentId: SECOND, draft: DRAFT, size: 'screen' },
    ]);
    expect(statuses).toEqual([
      { state: 'generating', error: undefined, progress: { stage: 'queued', detail: undefined, percent: undefined } },
      { state: 'error', error: `no ${DRAFT}`, refused: 404 },
    ]);
  });
});
