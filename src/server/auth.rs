use axum::{
    extract::{Request, State},
    http::{
        header::{CACHE_CONTROL, COOKIE, HOST, ORIGIN, SET_COOKIE},
        uri::Authority,
        HeaderMap, HeaderValue, Method, StatusCode, Uri,
    },
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path as FilePath,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use crate::{
    auth_registry::{AuthRegistry, AuthTokenRecord, AuthUserRecord, TokenScope, TOKEN_PREFIX},
    config::ServerAuthConfig,
    server::{api::ApiResponse, state::AppState},
};

pub use crate::auth_registry::AccessRole;

const SESSION_COOKIE_PREFIX: &str = "psf_guard_session";
const DEFAULT_SESSION_HOURS: u64 = 24 * 7;
const MAX_SESSIONS_PER_USER: usize = 128;
const LOGIN_ATTEMPTS_PER_SECOND: f64 = 4.0;
const LOGIN_ATTEMPT_BURST: f64 = 4.0;

#[derive(Debug, Clone)]
pub struct RequestAccess {
    pub role: AccessRole,
    pub username: Option<String>,
    /// True when an `Authorization: Bearer psfg_…` token authenticated the
    /// request rather than a browser session. Token management stays with
    /// sessions, so a token cannot mint more tokens.
    pub api_token: bool,
    /// What the token may be used for; `All` for a session.
    pub scope: TokenScope,
    /// Whether the request may save Studio documents: an editor's session
    /// or token, or a Studio token whose user is an editor.
    pub studio_writes: bool,
}

impl RequestAccess {
    /// Whether the request may manage the server: see server paths, change
    /// the registry, and read full errors. An editor, on a server that
    /// allows database management. A request with no access record comes
    /// from a server without accounts, where everyone is an editor.
    pub fn manages(access: Option<&Self>, state: &crate::server::state::AppState) -> bool {
        access.is_none_or(|access| access.role == AccessRole::ReadWrite)
            && state.access.database_management_allowed()
    }
}

#[derive(Clone)]
pub struct ServerAuth {
    users: Arc<RwLock<Vec<AuthUser>>>,
    tokens: Arc<RwLock<Vec<AuthTokenRecord>>>,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    login_rate_limit: Arc<Mutex<LoginRateLimit>>,
    user_management_lock: Arc<Mutex<()>>,
    session_ttl: Duration,
    cookie_security: CookieSecurity,
    session_cookie_name: String,
    allow_read_only_compute: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CookieSecurity {
    Auto,
    Always,
    Never,
}

#[derive(Clone)]
struct AuthUser {
    username: String,
    password_hash: String,
    role: AccessRole,
    email: Option<String>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct AuthUserSummary {
    pub username: String,
    pub role: AccessRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub email: Option<String>,
}

/// What a client may learn about a token after it is minted: everything but
/// the secret.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct AuthTokenSummary {
    pub id: String,
    pub username: String,
    pub label: String,
    /// The access the token grants now: its user's role, narrowed to
    /// read-only when the token asked for that.
    pub role: AccessRole,
    pub read_only: bool,
    /// `studio` for a PSF Studio connection.
    pub scope: TokenScope,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expires_at: Option<i64>,
}

/// What a bearer token grants now.
#[derive(Debug, Clone)]
pub(crate) struct TokenGrant {
    pub username: String,
    /// The token's access: its user's role, narrowed to read-only when the
    /// token is read-only.
    pub role: AccessRole,
    pub scope: TokenScope,
    /// The role of the token's user, which a Studio token's writes follow.
    pub user_role: AccessRole,
    /// A Studio token this use renewed: its id and new expiry, which the
    /// registry file still needs.
    pub renewed: Option<(String, i64)>,
}

/// How long after its last renewal a Studio token in use is renewed again,
/// so a busy connection writes the registry at most once a day.
const STUDIO_RENEW_SECONDS: i64 = 86_400;

/// The expiry a Studio token used at `now` moves to, when it is due for
/// renewal: 90 days from now, once a day at most. `None` when it is not
/// due, or never expires.
fn studio_renewal(expires_at: Option<i64>, now: i64) -> Option<i64> {
    let lifetime = i64::from(super::studio_connect::STUDIO_TOKEN_DAYS) * 86_400;
    let renewed = now + lifetime;
    expires_at.filter(|expires_at| renewed - *expires_at >= STUDIO_RENEW_SECONDS)?;
    Some(renewed)
}

/// A freshly minted token. The `token` field is the only time the secret
/// leaves the server.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "MintedAuthToken")]
pub struct MintedToken {
    pub token: String,
    pub summary: AuthTokenSummary,
    pub tokens: Vec<AuthTokenSummary>,
}

#[derive(Clone)]
struct Session {
    username: String,
    role: AccessRole,
    expires_at: Instant,
}

struct LoginRateLimit {
    available: f64,
    last_refill: Instant,
}

impl std::fmt::Debug for ServerAuth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ServerAuth")
            .field(
                "users",
                &self
                    .users
                    .read()
                    .unwrap()
                    .iter()
                    .map(|user| (&user.username, user.role, &user.email))
                    .collect::<Vec<_>>(),
            )
            .field("session_ttl", &self.session_ttl)
            .field("cookie_security", &self.cookie_security)
            .field("session_cookie_name", &self.session_cookie_name)
            .finish()
    }
}

impl ServerAuth {
    pub fn from_sources(
        config: Option<&ServerAuthConfig>,
        registry: &AuthRegistry,
        server_port: u16,
    ) -> anyhow::Result<Option<Self>> {
        let users = registry
            .users
            .iter()
            .map(|user| AuthUser {
                username: user.username.clone(),
                password_hash: user.password_hash().to_string(),
                role: user.role,
                email: user.email.clone(),
            })
            .collect::<Vec<_>>();
        if users.is_empty() {
            return Ok(None);
        }
        let session_hours = config
            .and_then(|config| config.session_hours)
            .unwrap_or(DEFAULT_SESSION_HOURS);
        if !(1..=24 * 90).contains(&session_hours) {
            anyhow::bail!("server.auth.session_hours must be between 1 and 2160");
        }
        Ok(Some(Self {
            users: Arc::new(RwLock::new(users)),
            tokens: Arc::new(RwLock::new(registry.tokens.clone())),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            login_rate_limit: Arc::new(Mutex::new(LoginRateLimit {
                available: LOGIN_ATTEMPT_BURST,
                last_refill: Instant::now(),
            })),
            user_management_lock: Arc::new(Mutex::new(())),
            session_ttl: Duration::from_secs(session_hours * 60 * 60),
            cookie_security: match config.and_then(|config| config.secure_cookie) {
                Some(true) => CookieSecurity::Always,
                Some(false) => CookieSecurity::Never,
                None => CookieSecurity::Auto,
            },
            session_cookie_name: format!("{SESSION_COOKIE_PREFIX}_{server_port}"),
            allow_read_only_compute: config.is_some_and(|config| config.allow_read_only_compute),
        }))
    }

    async fn authenticate_password(&self, username: &str, password: &str) -> Option<AuthUser> {
        let (user, password_hash) = {
            let users = self.users.read().unwrap();
            let user = users.iter().find(|user| user.username == username).cloned();
            // Check a real hash even for an unknown name. This keeps a caller
            // from learning valid usernames from the Argon2 timing difference.
            let password_hash = user
                .as_ref()
                .unwrap_or_else(|| &users[0])
                .password_hash
                .clone();
            (user, password_hash)
        };
        let password = password.to_string();
        let matches = tokio::task::spawn_blocking(move || {
            crate::auth_registry::verify_password_hash(&password_hash, &password)
        })
        .await
        .unwrap_or(false);
        if matches {
            user
        } else {
            None
        }
    }

    pub(crate) fn claim_login_slot(&self) -> bool {
        let mut limit = self.login_rate_limit.lock().unwrap();
        let now = Instant::now();
        let replenished = limit.available
            + now.duration_since(limit.last_refill).as_secs_f64() * LOGIN_ATTEMPTS_PER_SECOND;
        limit.available = replenished.min(LOGIN_ATTEMPT_BURST);
        limit.last_refill = now;
        if limit.available < 1.0 {
            return false;
        }
        limit.available -= 1.0;
        true
    }

    fn create_session(&self, user: &AuthUser) -> Option<String> {
        let users = self.users.read().unwrap();
        if !users.iter().any(|current| {
            current.username == user.username
                && current.password_hash == user.password_hash
                && current.role == user.role
        }) {
            return None;
        }
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let session = Session {
            username: user.username.clone(),
            role: user.role,
            expires_at: Instant::now() + self.session_ttl,
        };
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, session| session.expires_at > Instant::now());
        if sessions
            .values()
            .filter(|session| session.username == user.username)
            .count()
            >= MAX_SESSIONS_PER_USER
            && let Some(oldest) = sessions
                .iter()
                .filter(|(_, session)| session.username == user.username)
                .min_by_key(|(_, session)| session.expires_at)
                .map(|(token, _)| token.clone())
        {
            sessions.remove(&oldest);
        }
        sessions.insert(token.clone(), session);
        Some(token)
    }

    fn session(&self, token: &str) -> Option<Session> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, session| session.expires_at > Instant::now());
        sessions.get(token).cloned()
    }

    fn remove_session(&self, token: &str) {
        self.sessions.lock().unwrap().remove(token);
    }

    fn cookie(&self, token: &str, headers: &HeaderMap) -> HeaderValue {
        let mut value = format!(
            "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
            self.session_cookie_name,
            self.session_ttl.as_secs()
        );
        if self.cookie_is_secure(headers) {
            value.push_str("; Secure");
        }
        HeaderValue::from_str(&value).expect("session cookie contains safe characters")
    }

    fn clear_cookie(&self, headers: &HeaderMap) -> HeaderValue {
        let mut value = format!(
            "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
            self.session_cookie_name
        );
        if self.cookie_is_secure(headers) {
            value.push_str("; Secure");
        }
        HeaderValue::from_str(&value).expect("clear cookie contains safe characters")
    }

    fn cookie_is_secure(&self, headers: &HeaderMap) -> bool {
        match self.cookie_security {
            CookieSecurity::Always => true,
            CookieSecurity::Never => false,
            CookieSecurity::Auto => same_origin_request_is_https(headers).unwrap_or(true),
        }
    }

    fn can_compute(&self, role: AccessRole) -> bool {
        role == AccessRole::ReadWrite || self.allow_read_only_compute
    }

    /// Whether this server knows a user by that name now.
    pub fn has_user(&self, username: &str) -> bool {
        self.users
            .read()
            .unwrap()
            .iter()
            .any(|user| user.username == username)
    }

    pub(crate) fn user_summaries(&self) -> Vec<AuthUserSummary> {
        let mut users = self
            .users
            .read()
            .unwrap()
            .iter()
            .map(|user| AuthUserSummary {
                username: user.username.clone(),
                role: user.role,
                email: user.email.clone(),
            })
            .collect::<Vec<_>>();
        users.sort_by(|left, right| left.username.cmp(&right.username));
        users
    }

    fn update_users<T>(
        &self,
        registry_path: &FilePath,
        update: impl FnOnce(&mut AuthRegistry) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let _guard = self.user_management_lock.lock().unwrap();
        let mut registry = AuthRegistry::load(registry_path)?;
        let result = update(&mut registry)?;
        let mut users = self.users.write().unwrap();
        let old_users = users.clone();
        let next_users = registry
            .users
            .iter()
            .map(|user| AuthUser {
                username: user.username.clone(),
                password_hash: user.password_hash().to_string(),
                role: user.role,
                email: user.email.clone(),
            })
            .collect::<Vec<_>>();
        if next_users.is_empty() {
            anyhow::bail!("cannot remove the final browser user while the server is running");
        }
        if !next_users
            .iter()
            .any(|user| user.role == AccessRole::ReadWrite)
        {
            anyhow::bail!("user management must keep at least one editor account");
        }
        registry.save(registry_path)?;

        let changed = old_users
            .iter()
            .filter(|old| {
                next_users
                    .iter()
                    .find(|next| next.username == old.username)
                    .is_none_or(|next| {
                        next.role != old.role || next.password_hash != old.password_hash
                    })
            })
            .map(|user| user.username.as_str())
            .collect::<HashSet<_>>();
        if !changed.is_empty() {
            self.sessions
                .lock()
                .unwrap()
                .retain(|_, session| !changed.contains(session.username.as_str()));
        }
        *users = next_users;
        drop(users);
        *self.tokens.write().unwrap() = registry.tokens;
        Ok(result)
    }

    /// Resolve a bearer token to the user and role it grants now. An expired
    /// token, a token whose user is gone, or an unknown secret answer `None`.
    ///
    /// A Studio token renews as it is used: its expiry moves to 90 days from
    /// now, once a day at most. The change is made here at once, so other
    /// requests do not renew it again; [`Self::keep_token_expiry`] writes it
    /// to the registry file.
    pub(crate) fn token_access(&self, secret: &str) -> Option<TokenGrant> {
        let now = crate::auth_registry::unix_now();
        let mut renewed = None;
        let token = {
            let mut tokens = self.tokens.write().unwrap();
            let token = tokens
                .iter_mut()
                .find(|token| token.matches(secret))
                .filter(|token| !token.is_expired_at(now))?;
            if token.scope == TokenScope::Studio
                && let Some(expires_at) = studio_renewal(token.expires_at, now)
            {
                token.expires_at = Some(expires_at);
                renewed = Some((token.id.clone(), expires_at));
            }
            token.clone()
        };
        let user_role = self
            .users
            .read()
            .unwrap()
            .iter()
            .find(|user| user.username == token.username)
            .map(|user| user.role)?;
        let role = if token.read_only {
            AccessRole::ReadOnly
        } else {
            user_role
        };
        Some(TokenGrant {
            username: token.username,
            role,
            scope: token.scope,
            user_role,
            renewed,
        })
    }

    /// Writes a renewed token's expiry to the registry file.
    pub(crate) fn keep_token_expiry(
        &self,
        registry_path: &FilePath,
        id: &str,
        expires_at: i64,
    ) -> anyhow::Result<()> {
        self.update_users(registry_path, |registry| {
            registry.set_token_expiry(id, expires_at)
        })
    }

    fn token_summary(&self, token: &AuthTokenRecord) -> AuthTokenSummary {
        let user_role = self
            .users
            .read()
            .unwrap()
            .iter()
            .find(|user| user.username == token.username)
            .map(|user| user.role)
            .unwrap_or(AccessRole::ReadOnly);
        AuthTokenSummary {
            id: token.id.clone(),
            username: token.username.clone(),
            label: token.label.clone(),
            role: if token.read_only {
                AccessRole::ReadOnly
            } else {
                user_role
            },
            read_only: token.read_only,
            scope: token.scope,
            created_at: token.created_at,
            expires_at: token.expires_at,
        }
    }

    /// Tokens visible to a caller: every token, or one user's when `owner`
    /// is given. Newest first.
    pub(crate) fn token_summaries(&self, owner: Option<&str>) -> Vec<AuthTokenSummary> {
        let tokens = self.tokens.read().unwrap().clone();
        let mut summaries = tokens
            .iter()
            .filter(|token| owner.is_none_or(|owner| token.username == owner))
            .map(|token| self.token_summary(token))
            .collect::<Vec<_>>();
        summaries.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        summaries
    }

    pub(crate) fn create_token(
        &self,
        registry_path: &FilePath,
        username: &str,
        label: &str,
        read_only: bool,
        expires_in_days: Option<u32>,
        scope: TokenScope,
    ) -> anyhow::Result<MintedToken> {
        let (secret, record) =
            AuthTokenRecord::mint_scoped(username, label, read_only, expires_in_days, scope)?;
        let stored = record.clone();
        self.update_users(registry_path, move |registry| registry.add_token(stored))?;
        Ok(MintedToken {
            token: secret,
            summary: self.token_summary(&record),
            tokens: self.token_summaries(None),
        })
    }

    /// The id of the token whose secret this is, if it is known.
    pub(crate) fn token_id_of(&self, secret: &str) -> Option<String> {
        self.tokens
            .read()
            .unwrap()
            .iter()
            .find(|token| token.matches(secret))
            .map(|token| token.id.clone())
    }

    pub(crate) fn revoke_token(
        &self,
        registry_path: &FilePath,
        id: &str,
        owner: Option<&str>,
    ) -> anyhow::Result<()> {
        self.update_users(registry_path, |registry| {
            registry.revoke_token(id, owner).map(|_| ())
        })
    }

    pub(crate) fn add_user(
        &self,
        registry_path: &FilePath,
        username: &str,
        role: AccessRole,
        email: Option<&str>,
        password: &str,
    ) -> anyhow::Result<()> {
        let user = AuthUserRecord::new_with_email(username, role, email, password)?;
        self.update_users(registry_path, |registry| registry.add(user, false))
    }

    pub(crate) fn update_user(
        &self,
        registry_path: &FilePath,
        username: &str,
        role: AccessRole,
        email: Option<&str>,
        password: Option<&str>,
    ) -> anyhow::Result<()> {
        self.update_users(registry_path, |registry| {
            let user = registry
                .find_mut(username)
                .ok_or_else(|| anyhow::anyhow!("user '{username}' does not exist"))?;
            user.role = role;
            if let Some(email) = email {
                user.set_email(Some(email))?;
            }
            if let Some(password) = password {
                user.set_password(password)?;
            }
            Ok(())
        })
    }

    pub(crate) fn remove_user(
        &self,
        registry_path: &FilePath,
        username: &str,
    ) -> anyhow::Result<()> {
        self.update_users(registry_path, |registry| registry.remove(username))
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct AuthStatus {
    pub authentication_required: bool,
    pub authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<AccessRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub username: Option<String>,
    pub can_compute: bool,
}

pub async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let auth_status = if let Some(auth) = state.access.server_auth() {
        let session = session_from_headers(&auth, &headers);
        AuthStatus {
            authentication_required: true,
            authenticated: session.is_some(),
            role: session.as_ref().map(|session| session.role),
            can_compute: session
                .as_ref()
                .is_some_and(|session| auth.can_compute(session.role)),
            username: session.map(|session| session.username),
        }
    } else if state.access.anonymous_trusted() {
        AuthStatus {
            authentication_required: false,
            authenticated: true,
            role: Some(AccessRole::ReadWrite),
            username: None,
            can_compute: true,
        }
    } else {
        // A routable bind with no accounts. Report the truth: a login is
        // required and this caller does not have one. The browser shows the
        // sign-in page and the operator sees the startup warning.
        AuthStatus {
            authentication_required: true,
            authenticated: false,
            role: None,
            username: None,
            can_compute: false,
        }
    };
    (
        [(CACHE_CONTROL, "no-store")],
        Json(ApiResponse::success(auth_status)),
    )
        .into_response()
}

pub async fn login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<LoginRequest>,
) -> Response {
    let Some(auth) = state.access.server_auth() else {
        if !state.access.anonymous_trusted() {
            return no_accounts_response();
        }
        return Json(ApiResponse::success(AuthStatus {
            authentication_required: false,
            authenticated: true,
            role: Some(AccessRole::ReadWrite),
            username: None,
            can_compute: true,
        }))
        .into_response();
    };
    if !auth.claim_login_slot() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [
                (CACHE_CONTROL, HeaderValue::from_static("no-store")),
                (
                    axum::http::header::RETRY_AFTER,
                    HeaderValue::from_static("1"),
                ),
            ],
            Json(ApiResponse::<AuthStatus>::error(
                "Too many sign-in attempts; wait a moment and try again".to_string(),
            )),
        )
            .into_response();
    }
    let Some(user) = auth
        .authenticate_password(request.username.trim(), &request.password)
        .await
    else {
        return (
            StatusCode::UNAUTHORIZED,
            [(CACHE_CONTROL, "no-store")],
            Json(ApiResponse::<AuthStatus>::error(
                "The username or password is incorrect".to_string(),
            )),
        )
            .into_response();
    };
    let Some(token) = auth.create_session(&user) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(CACHE_CONTROL, "no-store")],
            Json(ApiResponse::<AuthStatus>::error(
                "The account changed during sign-in; try again".to_string(),
            )),
        )
            .into_response();
    };
    (
        StatusCode::OK,
        [
            (SET_COOKIE, auth.cookie(&token, &headers)),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        Json(ApiResponse::success(AuthStatus {
            authentication_required: true,
            authenticated: true,
            role: Some(user.role),
            username: Some(user.username.clone()),
            can_compute: auth.can_compute(user.role),
        })),
    )
        .into_response()
}

pub async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some(auth) = state.access.server_auth() else {
        return StatusCode::NO_CONTENT.into_response();
    };
    if let Some(token) = cookie_value(&headers, &auth.session_cookie_name) {
        auth.remove_session(token);
    }
    (
        StatusCode::NO_CONTENT,
        [
            (SET_COOKIE, auth.clear_cookie(&headers)),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    )
        .into_response()
}

pub async fn authorize_api(
    State(state): State<Arc<AppState>>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = api_path(request.uri().path());
    if request.method() != Method::OPTIONS {
        match super::director::pairing::authorize(&state, path, request.method(), request.headers())
            .await
        {
            Ok(true) => {
                let mut response = next.run(request).await;
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return response;
            }
            Err(response) => return response,
            Ok(false) => {}
        }
    }
    if request.method() == Method::OPTIONS
        || is_public_auth_path(path)
        || uses_remote_bearer_token(path)
    {
        return next.run(request).await;
    }

    let Some(auth) = state.access.server_auth() else {
        // No user accounts. A loopback server — the desktop app, or a
        // developer's own machine — keeps full access. A routable bind does
        // not: the port is open to the network, so it answers 401 until an
        // operator adds a user.
        if !state.access.anonymous_trusted() {
            return no_accounts_response();
        }
        request.extensions_mut().insert(RequestAccess {
            role: AccessRole::ReadWrite,
            username: None,
            api_token: false,
            scope: TokenScope::All,
            studio_writes: true,
        });
        return next.run(request).await;
    };

    // A bearer token wins over any cookie the client also sent: a script that
    // presents one wants to be judged by it.
    let (username, role, api_token, scope, studio_writes) =
        if let Some(secret) = bearer_token(request.headers()) {
            let Some(grant) = auth.token_access(secret) else {
                return (
                    StatusCode::UNAUTHORIZED,
                    [(CACHE_CONTROL, "no-store")],
                    Json(ApiResponse::<()>::error(
                        "The API token is invalid, expired, or revoked".to_string(),
                    )),
                )
                    .into_response();
            };
            let studio_writes = match grant.scope {
                TokenScope::All => grant.role == AccessRole::ReadWrite,
                TokenScope::Studio => grant.user_role == AccessRole::ReadWrite,
            };
            if let Some((id, expires_at)) = grant.renewed.clone()
                && let Ok(path) = super::handlers::require_registry_path(&state)
            {
                // The request goes on; the registry is written beside it.
                let path = crate::auth_registry::AuthRegistry::path_for_database_registry(&path);
                let auth = auth.clone();
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = auth.keep_token_expiry(&path, &id, expires_at) {
                        tracing::warn!("A Studio connection's renewal was not saved: {error}");
                    }
                });
            }
            (grant.username, grant.role, true, grant.scope, studio_writes)
        } else {
            let Some(session) = session_from_headers(&auth, request.headers()) else {
                return (
                    StatusCode::UNAUTHORIZED,
                    [(CACHE_CONTROL, "no-store")],
                    Json(ApiResponse::<()>::error("Sign in to continue".to_string())),
                )
                    .into_response();
            };
            let studio_writes = session.role == AccessRole::ReadWrite;
            (
                session.username,
                session.role,
                false,
                TokenScope::All,
                studio_writes,
            )
        };
    let can_compute = auth.can_compute(role);
    if let Some(refusal) = refusal(
        request.method(),
        path,
        role,
        scope,
        studio_writes,
        can_compute,
    ) {
        return (
            StatusCode::FORBIDDEN,
            [(CACHE_CONTROL, "no-store")],
            Json(ApiResponse::<()>::error(refusal.to_string())),
        )
            .into_response();
    }

    request.extensions_mut().insert(RequestAccess {
        role,
        username: Some(username),
        api_token,
        scope,
        studio_writes,
    });
    let mut response = next.run(request).await;
    mark_response_private(&mut response);
    response
}

/// Answer for a network caller on a server that has no user accounts. The
/// wording names the fix because only an operator can apply it.
pub(crate) const NO_ACCOUNTS_MESSAGE: &str =
    "This server has no user accounts. Add one with `psf-guard users add <name> \
     --role read-write`, then restart the server.";

fn no_accounts_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(CACHE_CONTROL, "no-store")],
        Json(ApiResponse::<()>::error(NO_ACCOUNTS_MESSAGE.to_string())),
    )
        .into_response()
}

/// Whether a bind host keeps the server on the machine that runs it.
/// `0.0.0.0` and `::` are not loopback: they accept traffic from the network.
/// An unresolvable name counts as routable, which is the safe answer.
pub(crate) fn host_is_loopback(host: &str) -> bool {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

fn session_from_headers(auth: &ServerAuth, headers: &HeaderMap) -> Option<Session> {
    auth.session(cookie_value(headers, &auth.session_cookie_name)?)
}

/// Scope one-shot outbound sign-in to the local interactive session. The
/// trusted account-free desktop has no session cookie and is one local owner.
pub(super) fn setup_owner(state: &AppState, headers: &HeaderMap) -> Option<String> {
    match state.access.server_auth() {
        None if state.access.anonymous_trusted() => Some("trusted-local".into()),
        None => None,
        Some(auth) => {
            let token = cookie_value(headers, &auth.session_cookie_name)?;
            let session = auth.session(token)?;
            (session.role == AccessRole::ReadWrite).then(|| crate::auth_registry::hash_token(token))
        }
    }
}

/// Infer the browser-facing scheme only from a same-origin request. `Origin`
/// is supplied by browsers for the login POST and survives an ordinary HTTPS
/// reverse proxy. Missing or mismatched headers return `None`, which keeps the
/// automatic policy fail-secure for scripts and cross-origin requests.
fn same_origin_request_is_https(headers: &HeaderMap) -> Option<bool> {
    let host = headers
        .get(HOST)?
        .to_str()
        .ok()?
        .trim()
        .parse::<Authority>()
        .ok()?;
    let origin = headers.get(ORIGIN)?.to_str().ok()?.parse::<Uri>().ok()?;
    let scheme_is_https = match origin.scheme_str() {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => true,
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => false,
        _ => return None,
    };
    let origin_authority = origin.authority()?;
    let default_port = if scheme_is_https { 443 } else { 80 };
    if !origin_authority.host().eq_ignore_ascii_case(host.host())
        || origin_authority.port_u16().unwrap_or(default_port)
            != host.port_u16().unwrap_or(default_port)
    {
        return None;
    }
    Some(scheme_is_https)
}

/// The secret from `Authorization: Bearer psfg_…`. Other bearer values are
/// not ours (remote sync keys live on routes this middleware skips) and read
/// as no token, so the cookie still gets its turn.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .trim();
    let (scheme, rest) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let secret = rest.trim();
    secret.starts_with(TOKEN_PREFIX).then_some(secret)
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .map(str::trim)
        .find_map(|cookie| cookie.strip_prefix(&format!("{name}=")))
}

fn uses_remote_bearer_token(path: &str) -> bool {
    path.starts_with("/sync/v1/")
        || path.starts_with("/workers/v1/")
        || (path.starts_with("/db/") && path.ends_with("/images/upload"))
}

fn is_public_auth_path(path: &str) -> bool {
    matches!(
        path,
        "/auth/status"
            | "/auth/login"
            | "/auth/logout"
            | "/auth/studio/connect"
            | "/auth/studio/token"
    )
}

/// Whether a path is one of a database's Studio documents: what a Studio
/// token may write.
pub(crate) fn is_studio_document_path(path: &str) -> bool {
    path.strip_prefix("/db/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, rest)| {
            rest == "studio-documents" || rest.starts_with("studio-documents/")
        })
}

/// The end of the path that answers where several Studio pictures'
/// renders stand: the one POST below `studio-documents` a reader may make.
pub(crate) const STUDIO_RENDER_STATUS_BATCH: &str = "/studio-documents/render/generation-status";

/// Where a Studio token revokes itself: the one `/auth/` path it may use.
pub(crate) const STUDIO_DISCONNECT_PATH: &str = "/auth/studio/disconnect";

pub(crate) const READ_ONLY_REFUSAL: &str = "This account has read-only access";
pub(crate) const STUDIO_SCOPE_REFUSAL: &str =
    "A PSF Studio connection can read, and save Studio documents, but not do this";

/// Why a request is refused, if it is: a write a read-only account may not
/// make, or anything a Studio token may not do. Studio documents follow
/// `studio_writes` rather than the role, so a Studio token of an editor
/// saves them although the token is read-only everywhere else.
fn refusal(
    method: &Method,
    path: &str,
    role: AccessRole,
    scope: TokenScope,
    studio_writes: bool,
    can_compute: bool,
) -> Option<&'static str> {
    let reads = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if is_studio_document_path(path) {
        // The batch status of pictures' renders is a POST that reads: it
        // queues nothing, as the status route of one picture queues
        // nothing.
        let reads = reads || path.ends_with(STUDIO_RENDER_STATUS_BATCH);
        return (!reads && !studio_writes).then_some(READ_ONLY_REFUSAL);
    }
    if scope == TokenScope::Studio
        && (path == "/mcp"
            || path.starts_with("/mcp/")
            || (path.starts_with("/auth/") && path != STUDIO_DISCONNECT_PATH)
            || (path == "/me/preferences" && !reads))
    {
        return Some(STUDIO_SCOPE_REFUSAL);
    }
    (role == AccessRole::ReadOnly && requires_write(method, path, can_compute)).then_some(
        if scope == TokenScope::Studio {
            STUDIO_SCOPE_REFUSAL
        } else {
            READ_ONLY_REFUSAL
        },
    )
}

fn requires_write(method: &Method, path: &str, can_compute: bool) -> bool {
    // A WBPP run's files sit in the operator's run folder, not the catalog:
    // reading them is an editor's, as starting the run is.
    if path.contains("/wbpp/runs/current/files/") && *method != Method::OPTIONS {
        return true;
    }
    // A backup holds every catalog and the server's settings: even listing
    // or downloading one is an editor's.
    if (path == "/backups" || path.starts_with("/backups/")) && *method != Method::OPTIONS {
        return true;
    }
    // A destination's address or token lets whoever holds it post to that
    // channel: even reading the alerts settings is an editor's.
    if (path == "/settings/alerts" || path.starts_with("/settings/alerts/"))
        && *method != Method::OPTIONS
    {
        return true;
    }
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    // MCP carries every operation as a POST and ends sessions with DELETE;
    // each tool checks the role itself. Token management checks ownership
    // in its handlers so a viewer can mint and revoke their own tokens, and
    // connect PSF Studio, whose token then reads only. A viewer saves their
    // own view preferences: they change no catalog.
    if path == "/mcp"
        || path.starts_with("/mcp/")
        || path.starts_with("/auth/tokens")
        || path.starts_with("/auth/studio/")
        || path == "/me/preferences"
    {
        return false;
    }
    if method != Method::POST {
        return true;
    }

    // A duplicate check reads rows and files and writes nothing. Its list
    // was a GET any reader could load before it became a job, so a
    // read-only account may run it too; the repair is an editor's.
    if path.ends_with("/images/generation-status")
        || path.ends_with("/stack-previews/calibration-masters/generation-status")
        || path.ends_with("/calibrations/generation-status")
        || path.ends_with("/calibrations/duplicates/check")
    {
        return false;
    }
    // Taking WBPP masters in writes files from a run folder; it is not a
    // display calculation.
    if !can_compute || path.ends_with("/stack-previews/wbpp/import") {
        return true;
    }

    // These POSTs calculate derived display data. They may populate caches,
    // but they do not change catalog grades, plans, files, or server config.
    // A page saying it shows a rig's flats lifts that rig's measuring for a
    // while, and may queue a check that writes flat measurements; it never
    // changes the frames, grades or plans a catalog records.
    !(path.ends_with("/astrometry")
        || path.ends_with("/satellites")
        || path.ends_with("/calibrations/flat-measure/watch")
        || path.contains("/stack-previews")
        || path == "/astrometry/catalogs/validate"
        || path == "/director/v1/night-plans"
        || (path.starts_with("/director/v1/projects/") && path.ends_with("/projection")))
}

fn api_path(path: &str) -> &str {
    path.strip_prefix("/api")
        .filter(|remaining| remaining.starts_with('/'))
        .unwrap_or(path)
}

fn mark_response_private(response: &mut Response) {
    let directives = response
        .headers()
        .get(CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|directive| {
            !directive.eq_ignore_ascii_case("private")
                && !directive.eq_ignore_ascii_case("public")
                && !directive.is_empty()
        })
        .collect::<Vec<_>>();
    let value = if directives.is_empty() {
        "private".to_string()
    } else {
        format!("private, {}", directives.join(", "))
    };
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_str(&value).expect("cache directives came from a valid header"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> ServerAuthConfig {
        ServerAuthConfig {
            session_hours: Some(12),
            secure_cookie: Some(true),
            allow_read_only_compute: false,
        }
    }

    fn test_auth_with_cookie_policy(secure_cookie: Option<bool>, port: u16) -> ServerAuth {
        let mut registry = AuthRegistry::default();
        registry
            .add(
                AuthUserRecord::new("viewer", AccessRole::ReadOnly, "viewer-secret").unwrap(),
                false,
            )
            .unwrap();
        registry
            .add(
                AuthUserRecord::new("editor", AccessRole::ReadWrite, "editor-secret").unwrap(),
                false,
            )
            .unwrap();
        let mut config = test_config();
        config.secure_cookie = secure_cookie;
        ServerAuth::from_sources(Some(&config), &registry, port)
            .unwrap()
            .unwrap()
    }

    fn test_auth() -> ServerAuth {
        test_auth_with_cookie_policy(Some(true), 3000)
    }

    fn browser_headers(origin: &str, host: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ORIGIN, HeaderValue::from_str(origin).unwrap());
        headers.insert(HOST, HeaderValue::from_str(host).unwrap());
        headers
    }

    #[tokio::test]
    async fn accepts_both_roles_and_creates_expiring_secure_cookies() {
        let auth = test_auth();
        let viewer = auth
            .authenticate_password("viewer", "viewer-secret")
            .await
            .unwrap();
        assert_eq!(viewer.role, AccessRole::ReadOnly);
        assert!(auth
            .authenticate_password("viewer", "wrong")
            .await
            .is_none());

        let token = auth.create_session(&viewer).unwrap();
        let cookie = auth
            .cookie(&token, &HeaderMap::new())
            .to_str()
            .unwrap()
            .to_string();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("Max-Age=43200"));
        assert!(cookie.contains("Secure"));
        assert_eq!(auth.session(&token).unwrap().username, "viewer");
    }

    #[test]
    fn automatic_cookie_security_follows_only_a_matching_browser_origin() {
        let auth = test_auth_with_cookie_policy(None, 3000);

        for headers in [
            browser_headers("http://guard.local:3000", "guard.local:3000"),
            browser_headers("http://guard.local", "guard.local:80"),
            browser_headers("http://[::1]", "[::1]:80"),
        ] {
            assert_eq!(same_origin_request_is_https(&headers), Some(false));
            assert!(!auth.cookie_is_secure(&headers));
        }
        for headers in [
            browser_headers("https://guard.local", "guard.local"),
            browser_headers("https://guard.local", "guard.local:443"),
        ] {
            assert_eq!(same_origin_request_is_https(&headers), Some(true));
            assert!(auth.cookie_is_secure(&headers));
        }
        let mismatched = browser_headers("http://other.local:3000", "guard.local:3000");
        assert_eq!(same_origin_request_is_https(&mismatched), None);
        assert!(auth.cookie_is_secure(&mismatched));
        assert!(auth.cookie_is_secure(&HeaderMap::new()));
    }

    #[test]
    fn explicit_cookie_security_overrides_the_browser_origin() {
        let http_headers = browser_headers("http://guard.local:3000", "guard.local:3000");
        assert!(test_auth_with_cookie_policy(Some(true), 3000).cookie_is_secure(&http_headers));
        assert!(
            !test_auth_with_cookie_policy(Some(false), 3000).cookie_is_secure(&HeaderMap::new())
        );
    }

    #[test]
    fn session_cookie_names_keep_loopback_ports_separate() {
        assert_eq!(
            test_auth_with_cookie_policy(None, 3000).session_cookie_name,
            "psf_guard_session_3000"
        );
        assert_eq!(
            test_auth_with_cookie_policy(None, 3001).session_cookie_name,
            "psf_guard_session_3001"
        );
    }

    #[tokio::test]
    async fn session_store_evicts_only_within_the_same_user() {
        let auth = test_auth();
        let viewer = auth
            .authenticate_password("viewer", "viewer-secret")
            .await
            .unwrap();
        let editor = auth
            .authenticate_password("editor", "editor-secret")
            .await
            .unwrap();
        let editor_session = auth.create_session(&editor).unwrap();
        let oldest_viewer = auth.create_session(&viewer).unwrap();
        for _ in 1..MAX_SESSIONS_PER_USER {
            let _ = auth.create_session(&viewer);
        }
        let _ = auth.create_session(&viewer);

        assert!(auth.session(&oldest_viewer).is_none());
        assert!(auth.session(&editor_session).is_some());
        assert_eq!(
            auth.sessions.lock().unwrap().len(),
            MAX_SESSIONS_PER_USER + 1
        );
    }

    #[test]
    fn studio_document_paths_are_a_databases_studio_documents_only() {
        assert!(is_studio_document_path("/db/main/studio-documents"));
        assert!(is_studio_document_path(
            "/db/main/studio-documents/abc/files/00"
        ));
        assert!(!is_studio_document_path("/db/main/studio-documents-old"));
        assert!(!is_studio_document_path(
            "/db/main/projects/1/studio-documents"
        ));
        assert!(!is_studio_document_path("/studio-documents"));
    }

    #[test]
    fn a_studio_token_writes_studio_documents_and_nothing_else() {
        let studio = |method: &Method, path: &str, writes: bool| {
            refusal(
                method,
                path,
                AccessRole::ReadOnly,
                TokenScope::Studio,
                writes,
                true,
            )
        };
        assert_eq!(
            studio(&Method::PUT, "/db/main/studio-documents/a", true),
            None
        );
        assert_eq!(
            studio(&Method::PUT, "/db/main/studio-documents/a", false),
            Some(READ_ONLY_REFUSAL)
        );
        assert_eq!(studio(&Method::GET, "/db/main/projects", false), None);
        // Display calculations a viewer may run, such as a frame's solve.
        assert_eq!(
            studio(&Method::POST, "/db/main/images/1/astrometry", true),
            None
        );
        for path in ["/db/main/images/1/grade", "/mcp", "/me/preferences"] {
            assert_eq!(
                studio(&Method::POST, path, true),
                Some(STUDIO_SCOPE_REFUSAL),
                "{path}"
            );
        }
        assert_eq!(
            studio(&Method::GET, "/auth/tokens", true),
            Some(STUDIO_SCOPE_REFUSAL)
        );
        // A session of a viewer may not save documents.
        assert_eq!(
            refusal(
                &Method::POST,
                "/db/main/studio-documents",
                AccessRole::ReadOnly,
                TokenScope::All,
                false,
                true
            ),
            Some(READ_ONLY_REFUSAL)
        );
    }

    /// A reader reads a picture's tree. An edit and a save of a picture on
    /// the web are writes: an editor makes them, and a viewer does not.
    #[test]
    fn a_reader_reads_a_studio_picture_s_tree_and_an_editor_edits_and_saves_it() {
        let picture = "/db/main/studio-documents/0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0";
        let tree = format!("{picture}/tree");
        assert!(is_studio_document_path(&tree));
        assert_eq!(
            refusal(
                &Method::GET,
                &tree,
                AccessRole::ReadOnly,
                TokenScope::All,
                false,
                true
            ),
            None
        );
        for path in [format!("{picture}/edit"), format!("{picture}/save")] {
            assert!(is_studio_document_path(&path));
            assert_eq!(
                refusal(
                    &Method::POST,
                    &path,
                    AccessRole::ReadOnly,
                    TokenScope::All,
                    false,
                    true
                ),
                Some(READ_ONLY_REFUSAL),
                "{path}"
            );
            assert_eq!(
                refusal(
                    &Method::POST,
                    &path,
                    AccessRole::ReadWrite,
                    TokenScope::All,
                    true,
                    true
                ),
                None,
                "{path}"
            );
            // A Studio token of a viewer saves nothing.
            assert_eq!(
                refusal(
                    &Method::POST,
                    &path,
                    AccessRole::ReadOnly,
                    TokenScope::Studio,
                    false,
                    true
                ),
                Some(READ_ONLY_REFUSAL),
                "{path}"
            );
        }
    }

    /// A reader reads a picture's render and its status; a draft render
    /// and an export are writes, which an editor's Studio token may make.
    #[test]
    fn a_reader_reads_a_studio_render_and_an_editor_asks_for_a_draft_or_an_export() {
        let render = "/db/main/studio-documents/0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0/render";
        let export = "/db/main/studio-documents/0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0/export";
        let as_viewer = |method: &Method, path: &str| {
            refusal(
                method,
                path,
                AccessRole::ReadOnly,
                TokenScope::All,
                false,
                true,
            )
        };
        for path in [
            render.to_string(),
            format!("{render}/status"),
            export.to_string(),
            format!("{export}/file"),
        ] {
            assert!(is_studio_document_path(&path));
            assert_eq!(as_viewer(&Method::GET, &path), None, "{path}");
        }
        // The batch status is a POST that reads; no other POST below a
        // document is.
        let batch = "/db/main/studio-documents/render/generation-status";
        assert!(is_studio_document_path(batch));
        assert_eq!(as_viewer(&Method::POST, batch), None);
        assert_eq!(
            as_viewer(&Method::POST, &format!("{render}/generation-status")),
            Some(READ_ONLY_REFUSAL)
        );
        for path in [render, export] {
            assert_eq!(
                as_viewer(&Method::POST, path),
                Some(READ_ONLY_REFUSAL),
                "{path}"
            );
            // An editor's Studio token, read-only everywhere else.
            assert_eq!(
                refusal(
                    &Method::POST,
                    path,
                    AccessRole::ReadOnly,
                    TokenScope::Studio,
                    true,
                    true
                ),
                None,
                "{path}"
            );
            assert_eq!(
                refusal(
                    &Method::POST,
                    path,
                    AccessRole::ReadWrite,
                    TokenScope::All,
                    true,
                    true
                ),
                None,
                "{path}"
            );
        }
    }

    #[test]
    fn read_only_rules_allow_derived_views_but_block_catalog_changes() {
        // Installing a catalog changes the server: checking what a
        // picture's Gaia DR4 sky cell needs and installing it are an
        // editor's, even for an account that may compute previews.
        for path in [
            "/astrometry/catalogs/gaia-dr4/offer",
            "/astrometry/catalogs/install",
        ] {
            assert!(requires_write(&Method::POST, path, true), "{path}");
        }
        // Night plans compute a preview and write nothing; marking a night
        // is an editor's.
        assert!(!requires_write(
            &Method::POST,
            "/director/v1/night-plans",
            true
        ));
        assert!(requires_write(
            &Method::POST,
            "/director/v1/night-plans",
            false
        ));
        assert!(requires_write(
            &Method::PUT,
            "/director/v1/night-availability/rig/x",
            true
        ));
        // A night's overrides change the program a Director rig pulls: an
        // editor's to save or clear, anyone's to read.
        assert!(requires_write(
            &Method::PUT,
            "/director/v1/rigs/x/night-overrides/2026-11-02",
            true
        ));
        assert!(requires_write(
            &Method::DELETE,
            "/director/v1/rigs/x/night-overrides/2026-11-02",
            true
        ));
        assert!(!requires_write(
            &Method::GET,
            "/director/v1/rigs/x/night-overrides/2026-11-02",
            true
        ));
        // A plan's projection schedules the rigs and writes nothing.
        assert!(!requires_write(
            &Method::POST,
            "/director/v1/projects/x/projection",
            true
        ));
        // Fetch now sends a site's location to a provider: an editor's.
        assert!(requires_write(
            &Method::POST,
            "/director/v1/sites/x/forecast/refresh",
            true
        ));
        assert!(!requires_write(
            &Method::GET,
            "/director/v1/sites/x/forecast",
            false
        ));
        // A backup holds every catalog: listing and downloading are an
        // editor's, as is starting one.
        assert!(requires_write(&Method::GET, "/backups", false));
        assert!(requires_write(
            &Method::GET,
            "/backups/files/downloads/psf-guard-backup-2026-10-16T130005Z-meta.zip",
            true,
        ));
        assert!(!requires_write(&Method::OPTIONS, "/backups", false));
        // An alert destination's address lets whoever holds it post to the
        // channel: reading the alerts settings is an editor's too.
        assert!(requires_write(&Method::GET, "/settings/alerts", true));
        assert!(requires_write(&Method::POST, "/settings/alerts/test", true));
        assert!(requires_write(&Method::POST, "/settings/alerts/pair", true));
        assert!(!requires_write(&Method::GET, "/settings/export", true));
        // Deleting a project, or allowing a deleted one back, is an
        // editor's, even for an account that may run calculations.
        assert!(!requires_write(
            &Method::GET,
            "/db/test/projects/1/removal",
            true
        ));
        assert!(requires_write(
            &Method::POST,
            "/db/test/projects/1/removal",
            true
        ));
        assert!(requires_write(
            &Method::POST,
            "/db/test/deleted-projects/1/allow",
            true
        ));
        assert!(!requires_write(
            &Method::POST,
            "/db/test/images/generation-status",
            false,
        ));
        assert!(!requires_write(
            &Method::POST,
            "/db/test/stack-previews/calibration-masters/generation-status",
            false,
        ));
        assert!(!requires_write(
            &Method::POST,
            "/db/test/calibrations/generation-status",
            false,
        ));
        assert!(requires_write(
            &Method::PUT,
            "/db/test/calibrations/frames/quality",
            false,
        ));
        // Saying a page shows a rig is a display hint; stopping or resuming
        // the job is an editor's.
        assert!(!requires_write(
            &Method::POST,
            "/db/test/calibrations/flat-measure/watch",
            true,
        ));
        assert!(requires_write(
            &Method::POST,
            "/db/test/calibrations/flat-measure/watch",
            false,
        ));
        for action in ["pause", "resume"] {
            for job in ["quality", "pregeneration", "flats", "sites"] {
                assert!(requires_write(
                    &Method::POST,
                    &format!("/db/test/jobs/{job}/{action}"),
                    true,
                ));
            }
        }
        // Any reader may check for duplicates, as any reader could load
        // the list; the repair and Stop are an editor's.
        for can_compute in [true, false] {
            assert!(!requires_write(
                &Method::POST,
                "/db/test/calibrations/duplicates/check",
                can_compute,
            ));
        }
        for action in ["repair", "stop"] {
            assert!(requires_write(
                &Method::POST,
                &format!("/db/test/calibrations/duplicates/{action}"),
                true,
            ));
        }
        assert!(requires_write(
            &Method::POST,
            "/db/test/images/12/astrometry",
            false,
        ));
        assert!(!requires_write(
            &Method::POST,
            "/db/test/images/12/astrometry",
            true,
        ));
        // A stack's own solve is a frame's: display data for a reader who
        // may compute.
        for path in [
            "/db/test/stack-previews/0123/0/fits/astrometry",
            "/db/test/stack-previews/color/0123/fits/astrometry",
        ] {
            assert!(requires_write(&Method::POST, path, false));
            assert!(!requires_write(&Method::POST, path, true));
        }
        assert!(requires_write(
            &Method::PUT,
            "/db/test/images/12/grade",
            true,
        ));
        assert!(requires_write(
            &Method::POST,
            "/db/test/analysis/quality-scan",
            true,
        ));
        assert!(requires_write(&Method::POST, "/databases/create", true,));
        assert!(requires_write(
            &Method::POST,
            "/db/test/projects/2/stack-previews/wbpp/import",
            true,
        ));
        // Choosing what a one-shot-color stack is split into writes channel
        // stacks; reading the choice does not.
        assert!(requires_write(
            &Method::PUT,
            "/db/test/projects/2/stack-previews/osc/modes",
            true,
        ));
        assert!(!requires_write(
            &Method::GET,
            "/db/test/projects/2/stack-previews/osc",
            true,
        ));
        // A WBPP run's files come from the operator's run folder.
        assert!(requires_write(
            &Method::GET,
            "/db/test/wbpp/runs/current/files/logs/run.log",
            true,
        ));
        assert!(!requires_write(
            &Method::GET,
            "/db/test/wbpp/runs/current",
            false
        ));
        // A viewer saves their own view preferences, by PATCH or by an old
        // tab's PUT, at that exact path only.
        for method in [Method::PATCH, Method::PUT] {
            assert!(!requires_write(&method, "/me/preferences", false));
            assert!(requires_write(&method, "/me/preferences/other", false));
            assert!(requires_write(&method, "/me/preferencesx", false));
        }
    }

    #[test]
    fn login_rate_limit_rejects_instead_of_queueing() {
        let auth = test_auth();
        for _ in 0..LOGIN_ATTEMPT_BURST as usize {
            assert!(auth.claim_login_slot());
        }
        assert!(!auth.claim_login_slot());
    }

    #[test]
    fn only_a_bind_that_stays_on_this_machine_counts_as_loopback() {
        assert!(host_is_loopback("127.0.0.1"));
        assert!(host_is_loopback("127.5.5.5"));
        assert!(host_is_loopback("localhost"));
        assert!(host_is_loopback("LocalHost"));
        assert!(host_is_loopback("::1"));
        assert!(host_is_loopback("[::1]"));
        assert!(host_is_loopback(" 127.0.0.1 "));

        assert!(!host_is_loopback("0.0.0.0"));
        assert!(!host_is_loopback("::"));
        assert!(!host_is_loopback("192.168.1.10"));
        assert!(!host_is_loopback("guard.example"));
        assert!(!host_is_loopback("localhost.example.com"));
        assert!(!host_is_loopback(""));
    }

    #[test]
    fn only_current_session_endpoints_are_public() {
        assert!(is_public_auth_path("/auth/status"));
        assert!(is_public_auth_path("/auth/login"));
        assert!(is_public_auth_path("/auth/logout"));
        assert!(!is_public_auth_path("/auth/passkeys/enroll"));
    }

    #[test]
    fn remote_bearer_routes_stay_separate() {
        assert_eq!(api_path("/api/auth/status"), "/auth/status");
        assert_eq!(api_path("/auth/status"), "/auth/status");
        assert!(uses_remote_bearer_token("/sync/v1/capabilities"));
        assert!(uses_remote_bearer_token("/db/test/images/upload"));
        assert!(!uses_remote_bearer_token("/db/test/images/12/grade"));
        // Workers check their own tokens; Settings › Workers needs a person.
        assert!(uses_remote_bearer_token("/workers/v1/register"));
        assert!(uses_remote_bearer_token("/workers/v1/sessions/s/claim"));
        assert!(!uses_remote_bearer_token("/workers"));
        assert!(!uses_remote_bearer_token("/workers/tokens"));
        assert!(!uses_remote_bearer_token("/workers/v1"));
        // A worker token is not an API token, so it reaches no other route.
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_static("Bearer psfw_0123"),
        );
        assert_eq!(bearer_token(&headers), None);
    }

    #[test]
    fn authenticated_responses_cannot_enter_shared_caches() {
        let mut response = Response::builder()
            .header(CACHE_CONTROL, "public, max-age=86400")
            .body(axum::body::Body::empty())
            .unwrap();
        mark_response_private(&mut response);

        assert_eq!(response.headers()[CACHE_CONTROL], "private, max-age=86400");
    }

    #[test]
    fn session_policy_without_users_keeps_authentication_off() {
        assert!(
            ServerAuth::from_sources(Some(&test_config()), &AuthRegistry::default(), 3000)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn registry_users_enable_automatic_auth_without_session_policy() {
        let mut registry = AuthRegistry::default();
        registry
            .add(
                crate::auth_registry::AuthUserRecord::new(
                    "viewer",
                    AccessRole::ReadOnly,
                    "viewer-password",
                )
                .unwrap(),
                false,
            )
            .unwrap();

        let auth = ServerAuth::from_sources(None, &registry, 3000)
            .unwrap()
            .unwrap();
        assert_eq!(auth.cookie_security, CookieSecurity::Auto);
        let user = auth
            .authenticate_password("viewer", "viewer-password")
            .await
            .unwrap();
        assert_eq!(user.role, AccessRole::ReadOnly);
    }

    #[tokio::test]
    async fn live_management_revokes_stale_sign_ins_and_keeps_an_editor() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("auth.json");
        let mut registry = AuthRegistry::default();
        registry
            .add(
                AuthUserRecord::new("only-editor", AccessRole::ReadWrite, "editor-password")
                    .unwrap(),
                false,
            )
            .unwrap();
        registry.save(&path).unwrap();
        let auth = ServerAuth::from_sources(None, &registry, 3000)
            .unwrap()
            .unwrap();
        let stale_user = auth
            .authenticate_password("only-editor", "editor-password")
            .await
            .unwrap();

        auth.update_user(
            &path,
            "only-editor",
            AccessRole::ReadWrite,
            None,
            Some("replacement-editor-password"),
        )
        .unwrap();
        assert!(auth.create_session(&stale_user).is_none());

        assert!(auth
            .update_user(&path, "only-editor", AccessRole::ReadOnly, None, None)
            .is_err());
        assert!(auth.remove_user(&path, "only-editor").is_err());
        assert_eq!(
            AuthRegistry::load(&path).unwrap().users[0].role,
            AccessRole::ReadWrite
        );
    }

    #[test]
    fn a_studio_token_renews_as_it_is_used_once_a_day() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("auth.json");
        let mut registry = AuthRegistry::default();
        registry
            .add(
                AuthUserRecord::new("editor", AccessRole::ReadWrite, "editor-password").unwrap(),
                false,
            )
            .unwrap();
        let now = crate::auth_registry::unix_now();
        let (studio_secret, mut studio) = AuthTokenRecord::mint_scoped(
            "editor",
            "PSF Studio on a Mac",
            true,
            Some(90),
            TokenScope::Studio,
        )
        .unwrap();
        // Last renewed ten days ago.
        studio.expires_at = Some(now + 80 * 86_400);
        let studio_id = studio.id.clone();
        registry.add_token(studio).unwrap();
        let (api_secret, mut api) =
            AuthTokenRecord::mint_scoped("editor", "script", false, Some(90), TokenScope::All)
                .unwrap();
        api.expires_at = Some(now + 80 * 86_400);
        registry.add_token(api).unwrap();
        registry.save(&path).unwrap();
        let auth = ServerAuth::from_sources(None, &registry, 3000)
            .unwrap()
            .unwrap();

        let (id, renewed) = auth.token_access(&studio_secret).unwrap().renewed.unwrap();
        assert_eq!(id, studio_id);
        assert!((renewed - (now + 90 * 86_400)).abs() <= 2);
        // The next request the same day does not renew it again.
        assert!(auth.token_access(&studio_secret).unwrap().renewed.is_none());
        // Only a Studio connection renews.
        assert!(auth.token_access(&api_secret).unwrap().renewed.is_none());

        auth.keep_token_expiry(&path, &id, renewed).unwrap();
        let kept = AuthRegistry::load(&path).unwrap();
        let token = kept
            .tokens
            .iter()
            .find(|token| token.id == studio_id)
            .unwrap();
        assert_eq!(token.expires_at, Some(renewed));
    }

    #[test]
    fn renewal_is_due_a_day_after_the_last() {
        let day = 86_400;
        let lifetime = 90 * day;
        assert_eq!(studio_renewal(Some(1_000 + lifetime), 1_000), None);
        assert_eq!(
            studio_renewal(Some(1_000 + lifetime - day + 1), 1_000),
            None
        );
        assert_eq!(
            studio_renewal(Some(1_000 + lifetime - day), 1_000),
            Some(1_000 + lifetime)
        );
        assert_eq!(studio_renewal(None, 1_000), None);
    }
}
