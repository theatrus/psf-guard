//! Who may use the server, and what the server shows every visitor.

use std::sync::RwLock;

use crate::ServerAuth;

/// Who may use the server, and what the server shows every visitor.
pub struct Access {
    /// Optional browser/server authentication. Tauri leaves this unset.
    server_auth: RwLock<Option<ServerAuth>>,
    /// Whether a caller without a session is trusted while no user accounts
    /// exist. True for a loopback bind — the desktop app and local
    /// development. False once the server listens on a routable address, so
    /// an open port cannot read or change a catalog without a login.
    anonymous_trusted: RwLock<bool>,
    /// Whether HTTP clients are allowed to call the database CRUD endpoints.
    /// Required *in addition to* the registry path being set, so an
    /// untrustworthy client cannot mutate the user's configuration even if
    /// the server has a registry to persist to.
    database_management: RwLock<bool>,
    /// Optional plain-text notice displayed below the application header.
    site_banner: RwLock<Option<psf_guard_core::config::SiteBannerConfig>>,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            server_auth: RwLock::new(None),
            anonymous_trusted: RwLock::new(true),
            database_management: RwLock::new(false),
            site_banner: RwLock::new(None),
        }
    }
}

impl Access {
    pub fn set_server_auth(&self, auth: Option<ServerAuth>) {
        *self.server_auth.write().unwrap() = auth;
    }

    pub fn server_auth(&self) -> Option<ServerAuth> {
        self.server_auth.read().unwrap().clone()
    }

    /// Say whether a session-less caller is trusted while the server has no
    /// user accounts. Loopback servers set this true; a routable bind sets it
    /// false so the API answers 401 until an operator adds a user.
    pub fn set_anonymous_trusted(&self, trusted: bool) {
        *self.anonymous_trusted.write().unwrap() = trusted;
    }

    pub fn anonymous_trusted(&self) -> bool {
        *self.anonymous_trusted.read().unwrap()
    }

    /// Toggle the database CRUD endpoints. When false, mutating routes on
    /// `/api/databases` return 403.
    pub fn set_database_management(&self, allow: bool) {
        *self.database_management.write().unwrap() = allow;
    }

    pub fn database_management_allowed(&self) -> bool {
        *self.database_management.read().unwrap()
    }

    pub fn set_site_banner(&self, banner: Option<psf_guard_core::config::SiteBannerConfig>) {
        *self.site_banner.write().unwrap() = banner;
    }

    pub fn site_banner(&self) -> Option<psf_guard_core::config::SiteBannerConfig> {
        self.site_banner.read().unwrap().clone()
    }
}
