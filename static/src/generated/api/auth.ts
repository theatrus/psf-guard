// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

export type AccessRole = "read_only" | "read_write";

/**
 * What a token may be used for.
 */
export type TokenScope = "all" | "studio";

export type AuthStatus = {
  authentication_required: boolean;
  authenticated: boolean;
  role?: AccessRole;
  username?: string;
  can_compute: boolean;
};

export type AccountPreferences = {
  schema_version: number;
  preferences: Record<string, unknown>;
  /**
   * When they were last saved; absent for a user who has saved none.
   */
  updated_unix_seconds?: number;
  /**
   * Keys the request carried that this server does not know, and so did
   * not keep.
   */
  ignored?: Array<string>;
};

export type AuthUserSummary = {
  username: string;
  role: AccessRole;
  email?: string;
};

export type CreateAuthUserRequest = {
  username: string;
  role: AccessRole;
  email?: string;
  password: string;
};

export type UpdateAuthUserRequest = {
  role: AccessRole;
  email?: string;
  password?: string;
};

/**
 * What a client may learn about a token after it is minted: everything but
 * the secret.
 */
export type AuthTokenSummary = {
  id: string;
  username: string;
  label: string;
  /**
   * The access the token grants now: its user's role, narrowed to
   * read-only when the token asked for that.
   */
  role: AccessRole;
  read_only: boolean;
  /**
   * `studio` for a PSF Studio connection.
   */
  scope: TokenScope;
  created_at: number;
  expires_at?: number;
};

export type StudioConnectWaiting = {
  user_code: string;
  client_name: string;
  expires_at: number;
  /**
   * Whether a Studio connection of this account may save documents.
   */
  saves_documents: boolean;
};

export type CreateAuthTokenRequest = {
  label: string;
  read_only?: boolean;
  expires_in_days?: number;
  /**
   * Mint for another user. Only an editor may set this.
   */
  username?: string;
};

/**
 * A freshly minted token. The `token` field is the only time the secret
 * leaves the server.
 */
export type MintedAuthToken = {
  token: string;
  summary: AuthTokenSummary;
  tokens: Array<AuthTokenSummary>;
};
