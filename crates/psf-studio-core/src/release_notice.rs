//! The release notice: `notice.json`, which tells PSF Guard and PSF Studio
//! that a newer release is ready. See `docs/UPDATES.md`.
//!
//! Each release publishes the notice on PSF Guard's update site and attaches
//! it to the GitHub release. A program fetches both, keeps each that passes
//! [`validate`], and uses the newer with [`newest`]. Each program fetches
//! the files itself: the PSF Guard server with its async HTTP client, and
//! PSF Studio with a blocking client on a thread of its own.

use serde::{Deserialize, Serialize};

/// The notice on PSF Guard's update site.
pub const WEBSITE_NOTICE_URL: &str = "https://updates.psf-guard.com/notice.json";
/// The notice attached to the latest GitHub release.
pub const GITHUB_NOTICE_URL: &str =
    "https://github.com/theatrus/psf-guard/releases/latest/download/notice.json";
/// Both notices, in the order to read them.
pub const NOTICE_URLS: [&str; 2] = [WEBSITE_NOTICE_URL, GITHUB_NOTICE_URL];

/// The User-Agent of a request for an update: the program, its version and
/// the operating system it runs on, such as `psf-guard/0.15.5 (macos)`. The
/// system is `macos`, `windows` or `linux` on the systems a release is for.
pub fn user_agent(program: &str, version: &str) -> String {
    format!("{program}/{version} ({})", std::env::consts::OS)
}

/// One release's notice.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReleaseNotice {
    pub schema_version: u32,
    /// The release's version, without a leading `v` once validated.
    pub version: String,
    /// The release's page: on GitHub or on PSF Guard's update site.
    pub release_url: String,
    /// The first sentence of the release notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub summary: Option<String>,
    /// `normal`, `recommended` or `required`.
    #[cfg_attr(feature = "ts", ts(type = "'normal' | 'recommended' | 'required'"))]
    pub urgency: String,
    /// A version older than this one is told the update is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub minimum_supported_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub published_at: Option<String>,
}

impl ReleaseNotice {
    fn semver(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.version).ok()
    }

    /// Whether this release is newer than `running`, the version of the
    /// program that reads it. A version that does not parse is never older.
    pub fn is_newer_than(&self, running: &str) -> bool {
        match (self.semver(), parse(running)) {
            (Some(release), Some(running)) => release > running,
            _ => false,
        }
    }

    /// Whether `running` must update: the notice says so, or `running` is
    /// older than the oldest version the release still supports. Only a
    /// notice newer than `running` can require an update.
    pub fn requires_update_from(&self, running: &str) -> bool {
        if !self.is_newer_than(running) {
            return false;
        }
        let below_minimum = self
            .minimum_supported_version
            .as_deref()
            .and_then(parse)
            .zip(parse(running))
            .is_some_and(|(minimum, running)| running < minimum);
        self.urgency == "required" || below_minimum
    }
}

fn parse(version: &str) -> Option<semver::Version> {
    semver::Version::parse(version.trim().trim_start_matches('v')).ok()
}

/// `notice` made safe to show, or `None` when it cannot be trusted: a
/// schema other than 1, a version that does not parse, or a release page
/// other than PSF Guard's releases on GitHub or a page on its update site.
/// The summary is trimmed to 240 characters, an unknown urgency is read as
/// `normal`, and fields that do not parse are dropped.
pub fn validate(mut notice: ReleaseNotice) -> Option<ReleaseNotice> {
    if notice.schema_version != 1 {
        return None;
    }
    notice.version = notice.version.trim().trim_start_matches('v').to_owned();
    semver::Version::parse(&notice.version).ok()?;

    let release_url = url::Url::parse(&notice.release_url).ok()?;
    let safe_host = matches!(
        release_url.host_str(),
        Some("updates.psf-guard.com") | Some("github.com")
    );
    let safe_github_path = release_url.host_str() != Some("github.com")
        || release_url
            .path()
            .starts_with("/theatrus/psf-guard/releases/");
    if release_url.scheme() != "https" || !safe_host || !safe_github_path {
        return None;
    }

    notice.summary = notice
        .summary
        .map(|summary| summary.trim().chars().take(240).collect::<String>())
        .filter(|summary| !summary.is_empty());
    notice.urgency = match notice.urgency.as_str() {
        "recommended" | "required" => notice.urgency,
        _ => "normal".to_owned(),
    };
    notice.minimum_supported_version = notice
        .minimum_supported_version
        .filter(|version| semver::Version::parse(version).is_ok());
    notice.published_at = notice
        .published_at
        .filter(|published| chrono::DateTime::parse_from_rfc3339(published).is_ok());
    Some(notice)
}

/// The newest of `notices`. Of two with the same version, the first is
/// kept, so the update site's copy wins over GitHub's.
pub fn newest(notices: impl IntoIterator<Item = ReleaseNotice>) -> Option<ReleaseNotice> {
    let mut selected: Option<(semver::Version, ReleaseNotice)> = None;
    for notice in notices {
        let Some(version) = notice.semver() else {
            continue;
        };
        if selected
            .as_ref()
            .is_none_or(|(current, _)| version > *current)
        {
            selected = Some((version, notice));
        }
    }
    selected.map(|(_, notice)| notice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(version: &str) -> ReleaseNotice {
        ReleaseNotice {
            schema_version: 1,
            version: version.to_owned(),
            release_url: format!("https://github.com/theatrus/psf-guard/releases/tag/v{version}"),
            summary: Some(" Release notes. ".to_owned()),
            urgency: "recommended".to_owned(),
            minimum_supported_version: Some("0.5.0".to_owned()),
            published_at: Some("2026-07-26T18:00:00Z".to_owned()),
        }
    }

    #[test]
    fn validates_and_sanitizes_public_notices() {
        let valid = validate(notice("v0.6.0")).unwrap();
        assert_eq!(valid.version, "0.6.0");
        assert_eq!(valid.summary.as_deref(), Some("Release notes."));

        let mut elsewhere = notice("0.6.0");
        elsewhere.release_url = "https://example.com/download".to_owned();
        assert!(validate(elsewhere).is_none());

        let mut other_repository = notice("0.6.0");
        other_repository.release_url = "https://github.com/someone/psf-guard/releases/".to_owned();
        assert!(validate(other_repository).is_none());

        let mut plain_http = notice("0.6.0");
        plain_http.release_url = "http://updates.psf-guard.com/notice".to_owned();
        assert!(validate(plain_http).is_none());

        let mut odd = notice("0.6.0");
        odd.urgency = "urgent".to_owned();
        odd.minimum_supported_version = Some("soon".to_owned());
        odd.published_at = Some("yesterday".to_owned());
        let odd = validate(odd).unwrap();
        assert_eq!(odd.urgency, "normal");
        assert_eq!(odd.minimum_supported_version, None);
        assert_eq!(odd.published_at, None);
    }

    #[test]
    fn an_update_request_names_the_operating_system() {
        let system = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        };
        assert_eq!(
            user_agent("psf-guard", "0.15.5"),
            format!("psf-guard/0.15.5 ({system})")
        );
    }

    #[test]
    fn the_newest_notice_wins_and_the_first_of_a_tie() {
        let mut website = notice("0.6.0");
        website.summary = Some("From the update site.".to_owned());
        let github = notice("0.6.0");
        let picked = newest([website.clone(), github]).unwrap();
        assert_eq!(picked.summary, website.summary);
        assert_eq!(
            newest([notice("0.6.0"), notice("0.7.0")]).unwrap().version,
            "0.7.0"
        );
        assert!(newest([]).is_none());
    }

    #[test]
    fn compares_with_the_running_version() {
        let release = validate(notice("0.15.1")).unwrap();
        assert!(release.is_newer_than("0.15.0"));
        assert!(release.is_newer_than("v0.15.0"));
        assert!(release.is_newer_than("0.15.1-dev"));
        assert!(!release.is_newer_than("0.15.1"));
        assert!(!release.is_newer_than("0.16.0-dev"));
        assert!(!release.is_newer_than("not a version"));

        // Recommended is not required, unless the running version is below
        // the minimum.
        assert!(!release.requires_update_from("0.15.0"));
        assert!(release.requires_update_from("0.4.9"));
        let mut required = release.clone();
        required.urgency = "required".to_owned();
        assert!(required.requires_update_from("0.15.0"));
        // The running version is already the release.
        assert!(!required.requires_update_from("0.15.1"));
    }
}
