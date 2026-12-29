// The connection every part of the API client shares: the server's address,
// the request instance and the helpers that build URLs.

import axios from 'axios';
import type { AxiosInstance, AxiosResponse } from 'axios';
import { AUTH_REQUIRED_EVENT } from '../auth/events';
import { getServerUrl } from '../utils/tauri';
import { BUILD_HEADER, noteServerBuild } from '../updates/pageBuild';
import type { ApiResponse } from './types';

// Store the initialized API instance and server URL
let initializedApi: AxiosInstance | null = null;
let cachedServerUrl: string | null = null;

export class CollaborationRequestError extends Error {
  readonly status: number | undefined;
  constructor(message: string, status: number | undefined) {
    super(message);
    this.name = 'CollaborationRequestError';
    this.status = status;
  }
}

// Initialize the API client
const initializeApi = async () => {
  if (!initializedApi) {
    const serverUrl = await getServerUrl();
    cachedServerUrl = serverUrl;

    const baseURL = serverUrl ? `${serverUrl}/api` : '/api';
    initializedApi = axios.create({
      baseURL,
      headers: {
        'Content-Type': 'application/json',
      },
      // The server sets no XSRF cookie. Without this, axios looks for one
      // before it sends each request, which delays the request.
      withXSRFToken: false,
    });

    // Every reply names the server's frontend build. A page served by that
    // same server can be reloaded into it; the desktop app's page ships
    // inside the app, so it has nothing to reload.
    const noteBuild = (response?: AxiosResponse) => {
      if (!serverUrl) noteServerBuild(response?.headers[BUILD_HEADER], response?.headers['cache-control']);
    };

    // Add response interceptor for error handling
    initializedApi.interceptors.response.use(
      (response) => {
        noteBuild(response);
        return response;
      },
      (error) => {
        if (axios.isAxiosError<ApiResponse<unknown>>(error)) {
          noteBuild(error.response);
          if (
            error.response?.status === 401
            && !error.config?.url?.startsWith('/auth/')
          ) {
            window.dispatchEvent(new Event(AUTH_REQUIRED_EVENT));
          }
          const message = error.response?.data?.error;
          if (message && typeof message === 'object') {
            const detail = message as { message: string; position: number; input?: string };
            return Promise.reject(Object.assign(new Error(detail.message), { position: detail.position, input: detail.input }));
          }
          // Axios retains request bodies and one-time sign-in replies.
          if (error.config?.url?.match(/^\/director\/v1\/(?:collaboration\/|rigs\/[^/]+\/collaboration)/)) {
            console.error('Collaboration API error:', { status: error.response?.status });
            return Promise.reject(new CollaborationRequestError(message || 'Collaboration request failed', error.response?.status));
          }
          console.error('API Error:', error);
          if (message) return Promise.reject(new Error(message, { cause: error }));
        } else {
          console.error('API Error:', error);
        }
        return Promise.reject(error);
      }
    );
  }
  return initializedApi;
};

// Get the API instance (initialize if needed)
export const getApi = async () => {
  return await initializeApi();
};

// Get cached server URL for synchronous URL building
export const getCachedServerUrl = (): string => {
  return cachedServerUrl || '';
};

// Build a per-DB path under /api/db/{dbId}.
export const dbPath = (dbId: string, path: string) => `/db/${encodeURIComponent(dbId)}${path}`;

/**
 * A route beside a FITS download that works on the same file, relative to the
 * API: `…/fits?v=r` becomes `…/fits/{leaf}?v=r`.
 */
export function fitsSiblingPath(fitsUrl: string, leaf: string): string {
  const base = `${getCachedServerUrl()}/api`;
  const relative = fitsUrl.startsWith(base)
    ? fitsUrl.slice(base.length)
    : fitsUrl.startsWith('/api/') ? fitsUrl.slice('/api'.length) : fitsUrl;
  const [path, query] = relative.split('?', 2);
  return `${path}/${leaf}${query ? `?${query}` : ''}`;
}

export const withServerUrl = (path: string): string => `${getCachedServerUrl()}${path}`;

/** The WBPP log stored with one of a project's WBPP stacks, as a download URL. */
export const wbppStackLogUrl = (dbId: string, projectId: number, jobId: string): string =>
  `${getCachedServerUrl()}/api${dbPath(dbId, `/projects/${projectId}/stack-previews/wbpp/${encodeURIComponent(jobId)}/log`)}`;

// Bump when response cache semantics change. Version 2 moves rendered images
// from a 24-hour freshness lifetime to mandatory revalidation; changing the
// URL prevents an older browser entry from hiding that new policy.
export const RENDERED_ARTIFACT_URL_VERSION = '2';
