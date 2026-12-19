pub use psf_studio_core::release_notice::ReleaseNotice;
use psf_studio_core::release_notice::{self, NOTICE_URLS};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct UpdateNoticeStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub notice: Option<ReleaseNotice>,
    pub checking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub checked_at_unix_seconds: Option<u64>,
}

#[derive(Default)]
struct CacheState {
    notice: Option<ReleaseNotice>,
    last_checked: Option<Instant>,
    checked_at_unix_seconds: Option<u64>,
    checking: bool,
}

#[derive(Clone)]
pub struct UpdateNoticeManager {
    inner: Arc<Mutex<CacheState>>,
    client: reqwest::Client,
    cache_ttl: Duration,
    urls: Arc<[String]>,
}

/// `PSF_GUARD_UPDATE_NOTICE=off` reads no release feed, so the server shows
/// no notice. The end-to-end specs set it: a release published while they
/// run would otherwise put its banner above the pages they measure.
fn feeds_off() -> bool {
    std::env::var_os("PSF_GUARD_UPDATE_NOTICE")
        .is_some_and(|value| value.eq_ignore_ascii_case("off"))
}

impl Default for UpdateNoticeManager {
    fn default() -> Self {
        let urls = if feeds_off() {
            Vec::new()
        } else {
            NOTICE_URLS.iter().map(|url| (*url).to_owned()).collect()
        };
        Self::new(CACHE_TTL, urls)
    }
}

impl UpdateNoticeManager {
    fn new(cache_ttl: Duration, urls: Vec<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent(release_notice::user_agent(
                "psf-guard",
                env!("CARGO_PKG_VERSION"),
            ))
            .build()
            .expect("update notice HTTP client should build");
        Self {
            inner: Arc::new(Mutex::new(CacheState::default())),
            client,
            cache_ttl,
            urls: urls.into(),
        }
    }

    pub fn snapshot(&self) -> UpdateNoticeStatus {
        let state = self.inner.lock().unwrap();
        UpdateNoticeStatus {
            notice: state.notice.clone(),
            checking: state.checking,
            checked_at_unix_seconds: state.checked_at_unix_seconds,
        }
    }

    /// Start a refresh only when the process cache is stale. HTTP handlers use
    /// this as a safety net; repeated page reloads only read the fresh cache.
    pub fn refresh_in_background_if_stale(&self) {
        if self.urls.is_empty() || !self.mark_refresh_started_if_stale() {
            return;
        }
        let manager = self.clone();
        tokio::spawn(async move {
            manager.run_marked_refresh().await;
        });
    }

    /// Refresh once at startup, then every 24 hours while `state`'s server
    /// runs.
    pub fn start_refresh_loop(&self, state: &std::sync::Arc<crate::server::state::AppState>) {
        self.refresh_in_background_if_stale();
        psf_guard_core::schedule::every(
            state,
            "update notice",
            psf_guard_core::schedule::Every::period(CACHE_TTL),
            |state| async move { state.update_notices.refresh_in_background_if_stale() },
        );
    }

    fn mark_refresh_started_if_stale(&self) -> bool {
        let mut state = self.inner.lock().unwrap();
        let fresh = state
            .last_checked
            .is_some_and(|checked| checked.elapsed() < self.cache_ttl);
        if state.checking || fresh {
            return false;
        }
        state.checking = true;
        true
    }

    async fn run_marked_refresh(&self) {
        let fetched = self.fetch_notice().await;
        let checked_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut state = self.inner.lock().unwrap();
        if let Some(notice) = fetched {
            tracing::info!(version = %notice.version, "Release notice cache refreshed");
            state.notice = Some(notice);
        } else {
            tracing::warn!("Release notice feeds returned no valid notice; keeping cached data");
        }
        state.last_checked = Some(Instant::now());
        state.checked_at_unix_seconds = Some(checked_at);
        state.checking = false;
    }

    async fn fetch_notice(&self) -> Option<ReleaseNotice> {
        let mut found = Vec::new();
        for url in self.urls.iter() {
            if let Ok(response) = self.client.get(url).send().await
                && response.status().is_success()
                && let Ok(notice) = response.json::<ReleaseNotice>().await
                && let Some(notice) = release_notice::validate(notice)
            {
                found.push(notice);
            }
        }
        release_notice::newest(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_cache_suppresses_reload_refreshes() {
        let manager = UpdateNoticeManager::new(Duration::from_secs(60), vec![]);
        assert!(manager.mark_refresh_started_if_stale());
        manager.run_marked_refresh().await;
        assert!(!manager.mark_refresh_started_if_stale());
        assert!(manager.snapshot().checked_at_unix_seconds.is_some());
    }

    /// The request a feed gets carries the version and the operating system.
    #[tokio::test]
    async fn a_check_sends_the_version_and_the_operating_system() {
        use axum::http::{header, HeaderMap};
        let agents = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&agents);
        let app = axum::Router::new().route(
            "/notice.json",
            axum::routing::get(move |headers: HeaderMap| async move {
                let agent = headers[header::USER_AGENT].to_str().unwrap().to_owned();
                seen.lock().unwrap().push(agent);
                "{}"
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/notice.json", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let manager = UpdateNoticeManager::new(Duration::from_secs(60), vec![url]);
        assert!(manager.fetch_notice().await.is_none());
        let expected = format!(
            "psf-guard/{} ({})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        );
        assert_eq!(*agents.lock().unwrap(), [expected]);
    }

    #[tokio::test]
    async fn no_feeds_are_never_checked() {
        let manager = UpdateNoticeManager::new(Duration::from_secs(60), vec![]);
        manager.refresh_in_background_if_stale();
        let status = manager.snapshot();
        assert!(!status.checking);
        assert!(status.notice.is_none());
        assert!(status.checked_at_unix_seconds.is_none());
    }
}
