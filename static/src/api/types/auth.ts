// Types for signing in, users, access tokens and a user's preferences.

export type AccessRole = 'read_only' | 'read_write';

export interface AuthStatus {
  authentication_required: boolean;
  authenticated: boolean;
  role?: AccessRole;
  username?: string;
  can_compute: boolean;
}

/** The signed-in user's view preferences, as `/api/me/preferences` keeps
 *  them: the keys of `DisplayPreferences` the server knows. */
export interface AccountPreferences {
  schema_version: number;
  preferences: Record<string, unknown>;
  updated_unix_seconds?: number;
  /** Keys the server did not know, and so did not keep. */
  ignored?: string[];
}

export interface AuthUserSummary {
  username: string;
  role: AccessRole;
  email?: string;
}

export interface CreateAuthUserRequest {
  username: string;
  role: AccessRole;
  email?: string;
  password: string;
}

export interface UpdateAuthUserRequest {
  role: AccessRole;
  email?: string;
  password?: string;
}

/** A personal API token, minus its secret. */
export interface AuthTokenSummary {
  id: string;
  username: string;
  label: string;
  /** The access the token grants now: its user's role, narrowed by read_only. */
  role: AccessRole;
  read_only: boolean;
  /** `studio` for a PSF Studio connection: it reads, and saves Studio
   *  documents when its user is an editor. */
  scope: 'all' | 'studio';
  /** Unix seconds. */
  created_at: number;
  /** Unix seconds; absent means the token does not expire. */
  expires_at?: number;
}

/** A PSF Studio waiting for a person to approve its code. */
export interface StudioConnectWaiting {
  user_code: string;
  /** The computer PSF Studio runs on, as it named itself. */
  client_name: string;
  /** Unix seconds. */
  expires_at: number;
  /** Whether a Studio connection of this account may save documents. */
  saves_documents: boolean;
}

export interface CreateAuthTokenRequest {
  label: string;
  read_only?: boolean;
  expires_in_days?: number;
  /** Mint for another user; editors only. */
  username?: string;
}

/** The one response that carries a token's secret. */
export interface MintedAuthToken {
  token: string;
  summary: AuthTokenSummary;
  tokens: AuthTokenSummary[];
}
