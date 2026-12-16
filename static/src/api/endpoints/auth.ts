// Signing in, users, access tokens, PSF Studio connections and a user's preferences.

import type {
  ApiResponse,
  AccountPreferences,
  AuthStatus,
  AuthTokenSummary,
  StudioConnectWaiting,
  AuthUserSummary,
  CreateAuthTokenRequest,
  CreateAuthUserRequest,
  MintedAuthToken,
  UpdateAuthUserRequest,
} from '../types';
import { getApi, getCachedServerUrl } from '../http';

export const authApi = {
  getAuthStatus: async (): Promise<AuthStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AuthStatus>>('/auth/status');
    if (!data.data) throw new Error(data.error || 'Failed to check sign-in status');
    return data.data;
  },

  login: async (username: string, password: string): Promise<AuthStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AuthStatus>>('/auth/login', {
      username,
      password,
    });
    if (!data.data) throw new Error(data.error || 'Sign in failed');
    return data.data;
  },

  logout: async (): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post('/auth/logout');
  },

  /** The signed-in user's saved view preferences. */
  getMyPreferences: async (): Promise<AccountPreferences> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AccountPreferences>>('/me/preferences');
    if (!data.data) throw new Error(data.error || 'Failed to load your preferences');
    return data.data;
  },

  /** Merge changes into the signed-in user's view preferences: each key
   *  given replaces that preference, and `null` resets it to the default.
   *  Keys left out keep what the server has. With `keepalive` the request
   *  outlives the page, for a save made as it closes. */
  patchMyPreferences: async (
    changes: Record<string, unknown>,
    options: { keepalive?: boolean } = {},
  ): Promise<void> => {
    const body = { schema_version: 1, preferences: changes };
    if (options.keepalive) {
      await fetch(`${getCachedServerUrl()}/api/me/preferences`, {
        method: 'PATCH',
        keepalive: true,
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      });
      return;
    }
    const apiInstance = await getApi();
    await apiInstance.patch<ApiResponse<AccountPreferences>>('/me/preferences', body);
  },

  getAuthUsers: async (): Promise<AuthUserSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AuthUserSummary[]>>('/auth/users');
    if (!data.data) throw new Error(data.error || 'Failed to load users');
    return data.data;
  },

  createAuthUser: async (request: CreateAuthUserRequest): Promise<AuthUserSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AuthUserSummary[]>>(
      '/auth/users',
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to add user');
    return data.data;
  },

  updateAuthUser: async (
    username: string,
    request: UpdateAuthUserRequest
  ): Promise<AuthUserSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<AuthUserSummary[]>>(
      '/auth/users/' + encodeURIComponent(username),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to update user');
    return data.data;
  },

  removeAuthUser: async (username: string): Promise<AuthUserSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<AuthUserSummary[]>>(
      '/auth/users/' + encodeURIComponent(username)
    );
    if (!data.data) throw new Error(data.error || 'Failed to remove user');
    return data.data;
  },

  getStudioConnect: async (code: string): Promise<StudioConnectWaiting> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioConnectWaiting>>(
      '/auth/studio/approve',
      { params: { code } }
    );
    if (!data.data) throw new Error(data.error || 'No PSF Studio is waiting with this code');
    return data.data;
  },

  decideStudioConnect: async (code: string, allow: boolean): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<unknown>>('/auth/studio/approve', {
      code,
      allow,
    });
    if (!data.success) throw new Error(data.error || 'The code could not be approved');
  },

  /** A one-time ticket for a link that opens PSF Studio, which lasts about
   *  a minute. */
  createStudioTicket: async (): Promise<string> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<{ ticket: string; expires_at: number }>>(
      '/auth/studio/ticket'
    );
    if (!data.data) throw new Error(data.error || 'PSF Studio could not be opened');
    return data.data.ticket;
  },

  getAuthTokens: async (): Promise<AuthTokenSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AuthTokenSummary[]>>('/auth/tokens');
    if (!data.data) throw new Error(data.error || 'Failed to load API tokens');
    return data.data;
  },

  createAuthToken: async (request: CreateAuthTokenRequest): Promise<MintedAuthToken> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<MintedAuthToken>>(
      '/auth/tokens',
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to create the API token');
    return data.data;
  },

  revokeAuthToken: async (id: string): Promise<AuthTokenSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<AuthTokenSummary[]>>(
      '/auth/tokens/' + encodeURIComponent(id)
    );
    if (!data.data) throw new Error(data.error || 'Failed to revoke the API token');
    return data.data;
  },
};
