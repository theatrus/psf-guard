import { beforeEach, describe, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '../../test/msw-server';

const { getServerUrl } = vi.hoisted(() => ({ getServerUrl: vi.fn() }));
vi.mock('../../utils/tauri', () => ({ getServerUrl }));

beforeEach(() => {
  vi.resetModules();
  getServerUrl.mockResolvedValue('');
});

/** A catalog of `count` lights, newest first, answering pages as the
 *  server does. */
function serveLights(count: number, requests: URLSearchParams[], arriving?: () => number) {
  server.use(http.get('*/api/db/:dbId/images', ({ request }) => {
    const params = new URL(request.url).searchParams;
    requests.push(params);
    const total = count + (arriving?.() ?? 0);
    const ids = Array.from({ length: total }, (_, index) => total - index);
    const offset = Number(params.get('offset') ?? 0);
    const limit = Number(params.get('limit') ?? 100);
    const page = ids.slice(offset, offset + limit).map((id) => ({ id }));
    return HttpResponse.json({ success: true, data: page });
  }));
}

describe('Reading every light', () => {
  it('reads a catalog larger than one page in pages, with the query on each', async () => {
    const requests: URLSearchParams[] = [];
    serveLights(12, requests);
    const { apiClient } = await import('../client');

    const images = await apiClient.getAllImages('main', { project_id: 3, nights: 'rig' }, 5);

    expect(images.map((image) => image.id)).toEqual(Array.from({ length: 12 }, (_, index) => 12 - index));
    expect(requests.map((params) => [params.get('offset'), params.get('limit')])).toEqual([
      ['0', '5'], ['5', '5'], ['10', '5'],
    ]);
    expect(requests.every((params) => params.get('project_id') === '3' && params.get('nights') === 'rig')).toBe(true);
  });

  it('asks once more when the last page is full, and stops on an empty one', async () => {
    const requests: URLSearchParams[] = [];
    serveLights(10, requests);
    const { apiClient } = await import('../client');

    const images = await apiClient.getAllImages('main', {}, 5);

    expect(images).toHaveLength(10);
    expect(requests.map((params) => params.get('offset'))).toEqual(['0', '5', '10']);
  });

  it('keeps a light once when a new light pushes it onto the next page', async () => {
    const requests: URLSearchParams[] = [];
    // A light arrives after the first page is read.
    serveLights(7, requests, () => (requests.length > 1 ? 1 : 0));
    const { apiClient } = await import('../client');

    const images = await apiClient.getAllImages('main', {}, 5);
    const ids = images.map((image) => image.id);

    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual(expect.arrayContaining([1, 2, 3, 4, 5, 6, 7]));
  });
});
