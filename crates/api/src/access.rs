//! Who a request comes from and what it may do.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum AccessRole {
    ReadOnly,
    ReadWrite,
}

impl fmt::Display for AccessRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ReadOnly => "read-only",
            Self::ReadWrite => "read-write",
        })
    }
}

/// What a token may be used for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
    /// Everything its user's role allows, narrowed by `read_only`.
    #[default]
    All,
    /// A PSF Studio connection: every read its user's role allows, and
    /// saving Studio documents when the user is an editor. Nothing else.
    ///
    /// A Studio token is stored with `read_only` set, so a PSF Guard
    /// that does not know this scope treats it as read-only, never as more.
    Studio,
}

impl TokenScope {
    pub fn is_all(&self) -> bool {
        *self == Self::All
    }
}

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
    /// allows database management (`management_allowed`). A request with
    /// no access record comes from a server without accounts, where
    /// everyone is an editor.
    pub fn manages(access: Option<&Self>, management_allowed: bool) -> bool {
        management_allowed && access.is_none_or(|access| access.role == AccessRole::ReadWrite)
    }
}
