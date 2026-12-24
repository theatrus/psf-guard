import { afterEach, expect, it, vi } from 'vitest';
import { http, HttpResponse } from 'msw';
import { server } from '../../test/msw-server';
import { getApi } from '../http';

afterEach(() => {
  vi.unstubAllGlobals();
});

it('sends a request without looking for an XSRF cookie first', async () => {
  const get = vi.fn(() => Promise.resolve(null));
  vi.stubGlobal('cookieStore', { get });
  server.use(http.get('/api/ping', () => HttpResponse.json({ success: true, data: null })));

  const api = await getApi();
  const response = await api.get('/ping');

  expect(response.status).toBe(200);
  expect(get).not.toHaveBeenCalled();
});
