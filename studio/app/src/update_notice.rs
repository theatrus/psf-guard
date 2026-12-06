//! Whether a newer PSF Studio is out.
//!
//! Studio reads PSF Guard's release notice (`notice.json`, see
//! `docs/UPDATES.md`) from PSF Guard's update site and from the latest
//! GitHub release, once a day, on a thread of its own. Studio has PSF
//! Guard's version number, so a release newer than this build is a newer
//! Studio too. The top bar then shows **Update available**, which opens
//! Settings, and Settings shows the release and where to get it.
//!
//! What Studio last read, and a person's choices, are kept in
//! `update-notice.json` in its settings folder, so the Studio windows on a
//! computer read the notice once a day between them. A person can hide the
//! top bar's button until a newer release, or turn the check off.
//! `PSF_STUDIO_UPDATE_NOTICE=off` turns it off for one start.

use super::panes::{PANE, QUIET, SELECTED, TEXT, WARNING};
use super::settings::BUILD_VERSION;
use super::{servers, Studio};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context};
use psf_studio_core::release_notice::{self, ReleaseNotice, NOTICE_URLS};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a notice that was read stays current.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// How long Studio waits to read again after neither feed answered.
const RETRY: Duration = Duration::from_secs(60 * 60);
/// How often Studio reads the kept file again, for a check another window
/// made or a choice made in it.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// How long Studio waits for each feed.
const TIMEOUT: Duration = Duration::from_secs(12);
/// How long a window waits for another to finish changing the kept file.
/// A change takes a few milliseconds; the limit keeps a window from
/// stopping behind a Studio that is paused while it holds the lock.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// What `update-notice.json` keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// Whether Studio reads the release notice.
    #[serde(default = "on")]
    check: bool,
    /// When a feed last answered, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked_at: Option<u64>,
    /// The newest notice read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notice: Option<ReleaseNotice>,
    /// The release whose button a person hid. A newer release shows the
    /// button again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hidden_version: Option<String>,
}

fn on() -> bool {
    true
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            check: true,
            checked_at: None,
            notice: None,
            hidden_version: None,
        }
    }
}

impl Kept {
    fn read(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Reads the file again, applies `change`, and writes it: another
    /// window may have written it since this one read it.
    ///
    /// The read, the change and the write happen while this window holds
    /// the lock on `update-notice.json.lock`, which every Studio on the
    /// computer takes before changing the file. Without it, a check that
    /// read the file before another window turned the check off, or hid
    /// the button, would write the earlier choice back. The operating
    /// system releases the lock when the file is closed, or when Studio
    /// quits or stops part way. When the lock cannot be taken within
    /// [`LOCK_WAIT`], or the folder has no locks, the change is made
    /// without it.
    fn change(path: &Path, change: impl FnOnce(&mut Self)) -> Self {
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        // Held until the end of this function, which closes the file.
        let _lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("json.lock"))
            .ok()
            .filter(take_lock);
        let mut kept = Self::read(path);
        change(&mut kept);
        if let Ok(text) = serde_json::to_string_pretty(&kept) {
            // Each process writes its own partial file and renames it over,
            // so a window reading the file meanwhile reads one whole file.
            let partial = path.with_extension(format!("json.{}.partial", std::process::id()));
            if std::fs::write(&partial, text).is_ok() {
                let _ = std::fs::rename(&partial, path);
            }
        }
        kept
    }

    /// Whether the notice is due to be read at `now`, in Unix seconds.
    fn due(&self, now: u64) -> bool {
        self.check
            && self
                .checked_at
                // A time ahead of now is a clock that was wrong.
                .is_none_or(|checked| checked > now || now - checked >= FRESH.as_secs())
    }
}

/// Takes the lock on `file`, waiting up to [`LOCK_WAIT`] while another
/// window holds it. Returns whether it was taken.
fn take_lock(file: &std::fs::File) -> bool {
    let until = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return true,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return false,
        }
    }
}

fn file() -> PathBuf {
    servers::settings_folder().join("update-notice.json")
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Whether `PSF_STUDIO_UPDATE_NOTICE=off` turned the check off.
fn turned_off_for_this_start() -> bool {
    std::env::var_os("PSF_STUDIO_UPDATE_NOTICE")
        .is_some_and(|value| value.eq_ignore_ascii_case("off"))
}

/// Whether this PSF Studio came inside PSF Guard's desktop app, which
/// updates it: in the macOS app's `Contents/Helpers`, or beside
/// `psf-guard.exe` in the Windows installation.
fn came_with_psf_guard() -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    if cfg!(target_os = "macos") {
        program.to_string_lossy().contains(".app/Contents/Helpers/")
    } else if cfg!(windows) {
        program
            .parent()
            .is_some_and(|folder| folder.join("psf-guard.exe").is_file())
    } else {
        false
    }
}

/// Reads both feeds and returns the newest notice that passes
/// [`release_notice::validate`]; `None` when neither answered with one.
fn read_feeds() -> Option<ReleaseNotice> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(format!("psf-studio/{BUILD_VERSION}"))
        .build()
        .into();
    let found = NOTICE_URLS.iter().filter_map(|url| {
        let mut response = agent.get(*url).call().ok()?;
        let notice = response.body_mut().read_json::<ReleaseNotice>().ok()?;
        release_notice::validate(notice)
    });
    release_notice::newest(found)
}

/// The check: what was read, and the read under way.
pub(super) struct UpdateCheck {
    kept: Kept,
    path: PathBuf,
    /// Filled by the thread reading the feeds: the notice, or `None` when
    /// neither answered.
    reading: Option<Arc<Mutex<Option<Option<ReleaseNotice>>>>>,
    /// When the kept file is read again.
    look_again: Instant,
    /// When neither feed last answered.
    failed: Option<Instant>,
    off_for_this_start: bool,
    with_psf_guard: bool,
}

impl Default for UpdateCheck {
    fn default() -> Self {
        let path = file();
        Self {
            kept: Kept::read(&path),
            path,
            reading: None,
            look_again: Instant::now(),
            failed: None,
            off_for_this_start: turned_off_for_this_start(),
            with_psf_guard: came_with_psf_guard(),
        }
    }
}

impl UpdateCheck {
    /// The release to tell a person about: one newer than this build, while
    /// the check is on.
    fn offer(&self) -> Option<&ReleaseNotice> {
        if self.off_for_this_start || !self.kept.check {
            return None;
        }
        self.kept
            .notice
            .as_ref()
            .filter(|notice| notice.is_newer_than(BUILD_VERSION))
    }

    /// Whether the top bar shows its button. A required update shows it
    /// even after a person hid it.
    fn shows_button(&self) -> bool {
        self.offer().is_some_and(|notice| {
            notice.requires_update_from(BUILD_VERSION)
                || self
                    .kept
                    .hidden_version
                    .as_deref()
                    .is_none_or(|hidden| notice.is_newer_than(hidden))
        })
    }
}

impl Studio {
    /// Keeps the check going: takes in what the feeds answered, and starts
    /// a read when the notice is due. Called a few times a second.
    pub(super) fn follow_update_check(&mut self) {
        let check = &mut self.update_check;
        if let Some(read) = check
            .reading
            .as_ref()
            .and_then(|slot| slot.lock().expect("release notice").take())
        {
            check.reading = None;
            match read {
                Some(notice) => {
                    check.failed = None;
                    let now = unix_now();
                    check.kept = Kept::change(&check.path, |kept| {
                        kept.checked_at = Some(now);
                        kept.notice = Some(notice);
                    });
                }
                None => check.failed = Some(Instant::now()),
            }
        }
        if check.off_for_this_start || check.reading.is_some() || Instant::now() < check.look_again
        {
            return;
        }
        check.look_again = Instant::now() + LOOK_AGAIN;
        check.kept = Kept::read(&check.path);
        let retry_waits = check.failed.is_some_and(|failed| failed.elapsed() < RETRY);
        if !check.kept.due(unix_now()) || retry_waits {
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        std::thread::spawn(move || {
            let notice = read_feeds();
            *filled.lock().expect("release notice") = Some(notice);
        });
        check.reading = Some(slot);
    }

    fn hide_update_button(&mut self) {
        let Some(version) = self
            .update_check
            .offer()
            .map(|notice| notice.version.clone())
        else {
            return;
        };
        self.update_check.kept = Kept::change(&self.update_check.path, |kept| {
            kept.hidden_version = Some(version);
        });
    }

    fn set_update_check(&mut self, check: bool) {
        self.update_check.kept = Kept::change(&self.update_check.path, |kept| kept.check = check);
        // Turned on: read now when the notice is due.
        self.update_check.look_again = Instant::now();
        self.update_check.failed = None;
    }

    /// The top bar's **Update available** button, while a newer release is
    /// out and the button is not hidden. It opens Settings.
    pub(super) fn update_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.update_check.shows_button() {
            return None;
        }
        let notice = self.update_check.offer()?;
        let required = notice.requires_update_from(BUILD_VERSION);
        let label = if required {
            "Update required"
        } else {
            "Update available"
        };
        let what = format!(
            "PSF Studio {} is out; this is {BUILD_VERSION}. Click to open Settings, which shows the new version and how to install it.",
            notice.version
        );
        Some(
            div()
                .id("update-available")
                .flex_none()
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
                .whitespace_nowrap()
                .text_color(rgb(TEXT))
                .bg(rgb(if required { WARNING } else { SELECTED }))
                .role(gpui::Role::Button)
                .aria_label(format!("{label}: {what}"))
                .child(label)
                .tooltip(super::top_bar::tip(label, what))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_settings(true);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The Settings block about a newer release, while there is one.
    pub(super) fn update_settings_block(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let notice = self.update_check.offer()?.clone();
        let required = notice.requires_update_from(BUILD_VERSION);
        let how = if self.update_check.with_psf_guard {
            "This PSF Studio came with the PSF Guard desktop app. Install PSF Guard's update when PSF Guard offers it, and PSF Studio is updated with it."
        } else if cfg!(target_os = "macos") {
            "Download the PSF Studio disk image from the release page, open it and drag PSF Studio into Applications."
        } else if cfg!(target_os = "linux") {
            "Download the archive or the AppImage from the release page. Run the archive's install.sh again, or replace the AppImage you start."
        } else {
            "Download PSF Studio from the release page."
        };
        let url = notice.release_url.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded_md()
                .bg(rgb(PANE))
                .border_1()
                .border_color(rgb(if required { WARNING } else { SELECTED }))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("PSF Studio {} is available", notice.version)),
                )
                .when_some(notice.summary.clone(), |block, summary| {
                    block.child(Self::note(summary))
                })
                .child(Self::note(
                    format!(
                        "This is PSF Studio {BUILD_VERSION}. {}",
                        if required {
                            "The release marks this update as required."
                        } else if notice.urgency == "recommended" {
                            "The release recommends this update."
                        } else {
                            ""
                        }
                    )
                    .trim_end()
                    .to_string(),
                ))
                .child(Self::note(how))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Self::act(
                            "Open the release page",
                            "update-release-page",
                            true,
                            cx,
                            move |_| super::server_panel::open_in_browser(&url),
                        ))
                        .when(self.update_check.shows_button() && !required, |row| {
                            row.child(Self::act(
                                "Hide until the next release",
                                "update-hide",
                                false,
                                cx,
                                |this| this.hide_update_button(),
                            ))
                        }),
                ),
        )
    }

    /// The About block's switch for the check, and what it last found.
    pub(super) fn update_check_field(&self, cx: &mut Context<Self>) -> gpui::Div {
        let check = &self.update_check;
        let on = check.kept.check;
        let state = if check.off_for_this_start {
            "PSF_STUDIO_UPDATE_NOTICE=off is set, so Studio does not check for new versions while it runs.".to_string()
        } else if !on {
            "Studio does not check for new versions.".to_string()
        } else if check.reading.is_some() {
            "Checking for a new version…".to_string()
        } else {
            let when = check
                .kept
                .checked_at
                .map(|checked| super::server_panel::ago(checked as i64, unix_now() as i64));
            let found = match (self.update_check.offer(), &check.kept.notice) {
                (Some(notice), _) => format!("PSF Studio {} is available.", notice.version),
                (None, Some(_)) => "This is the newest version.".to_string(),
                (None, None) => String::new(),
            };
            match (when, check.failed.is_some()) {
                (Some(when), false) => format!("Last checked {when}. {found}"),
                (Some(when), true) => format!(
                    "The last check could not reach the release notice; Studio tries again within an hour. Last checked {when}. {found}"
                ),
                (None, true) => "The check could not reach the release notice; Studio tries again within an hour.".to_string(),
                (None, false) => "Not checked yet.".to_string(),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Self::field(
                "Check for new versions",
                Self::segmented()
                    .child(Self::act("On", "update-check-on", on, cx, |this| {
                        this.set_update_check(true)
                    }))
                    .child(Self::act("Off", "update-check-off", !on, cx, |this| {
                        this.set_update_check(false)
                    })),
            ))
            .child(Self::note(state.trim_end().to_string()))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child("Once a day, Studio reads PSF Guard's release notice from updates.psf-guard.com and GitHub. The request carries Studio's version number and nothing about you or your pictures. Studio downloads and installs nothing by itself."),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(version: &str, urgency: &str) -> ReleaseNotice {
        ReleaseNotice {
            schema_version: 1,
            version: version.to_owned(),
            release_url: format!("https://github.com/theatrus/psf-guard/releases/tag/v{version}"),
            summary: Some("A release.".to_owned()),
            urgency: urgency.to_owned(),
            minimum_supported_version: None,
            published_at: None,
        }
    }

    fn check(kept: Kept) -> UpdateCheck {
        UpdateCheck {
            kept,
            path: PathBuf::new(),
            reading: None,
            look_again: Instant::now(),
            failed: None,
            off_for_this_start: false,
            with_psf_guard: false,
        }
    }

    /// A version well past any build of this source.
    const NEWER: &str = "999.0.0";

    #[test]
    fn the_notice_is_kept_and_changed_without_losing_other_choices() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("update-notice.json");
        // Nothing kept yet, or a file that is not the notice: check, and due.
        assert_eq!(Kept::read(&path), Kept::default());
        assert!(Kept::default().check);
        assert!(Kept::default().due(1_000_000));

        Kept::change(&path, |kept| {
            kept.hidden_version = Some("0.16.0".to_owned())
        });
        let kept = Kept::change(&path, |kept| {
            kept.checked_at = Some(1_000_000);
            kept.notice = Some(notice("0.16.0", "normal"));
        });
        assert_eq!(Kept::read(&path), kept);
        assert_eq!(kept.hidden_version.as_deref(), Some("0.16.0"));
        // Only the kept file and its lock are left in the folder: no
        // partial file.
        let mut names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["update-notice.json", "update-notice.json.lock"]);

        // Fresh for a day; a clock behind the kept time reads again.
        assert!(!kept.due(1_000_000 + 3600));
        assert!(kept.due(1_000_000 + 24 * 3600));
        assert!(kept.due(999_000));
        // Off: never due.
        let off = Kept::change(&path, |kept| kept.check = false);
        assert!(!off.due(2_000_000));

        // A file from before a field existed keeps the check on.
        std::fs::write(&path, "{}").unwrap();
        assert!(Kept::read(&path).check);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Kept::read(&path), Kept::default());
    }

    /// A check that ends while another window changes a choice: the check
    /// has read the file, and the other window then turns the check off or
    /// hides the button before the check writes. The choice must survive,
    /// and so must what the check read.
    #[test]
    fn a_check_that_ends_keeps_a_choice_made_meanwhile() {
        use std::sync::mpsc::channel;
        use std::time::Duration;

        type Choice = fn(&mut Kept);
        let choices: [(&str, Choice); 2] = [
            ("the check off", |kept| kept.check = false),
            ("the button hidden", |kept| {
                kept.hidden_version = Some("0.16.0".to_owned())
            }),
        ];
        for (what, choice) in choices {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("update-notice.json");
            let (read, has_read) = channel();
            let (go_on, may_go_on) = channel::<()>();
            // The check's window: it reads the file, then waits before it
            // writes.
            let checking = {
                let path = path.clone();
                std::thread::spawn(move || {
                    Kept::change(&path, |kept| {
                        read.send(()).unwrap();
                        may_go_on.recv().unwrap();
                        kept.checked_at = Some(1_000_000);
                        kept.notice = Some(notice("0.16.0", "normal"));
                    })
                })
            };
            has_read.recv().unwrap();
            // The other window makes its choice while the check waits.
            let (chose, has_chosen) = channel();
            let choosing = {
                let path = path.clone();
                std::thread::spawn(move || {
                    let kept = Kept::change(&path, choice);
                    chose.send(()).unwrap();
                    kept
                })
            };
            // The choice waits for the check's write: it is not done
            // while the check holds the file.
            assert!(
                has_chosen.recv_timeout(Duration::from_millis(300)).is_err(),
                "{what}: the choice was written while the check held the file"
            );
            go_on.send(()).unwrap();
            checking.join().unwrap();
            let chosen = choosing.join().unwrap();
            let kept = Kept::read(&path);
            assert_eq!(kept, chosen, "{what}");
            let mut expected = Kept {
                checked_at: Some(1_000_000),
                notice: Some(notice("0.16.0", "normal")),
                ..Kept::default()
            };
            choice(&mut expected);
            assert_eq!(kept, expected, "{what}");
        }
    }

    /// A window paused while it holds the lock stops no other window for
    /// long: after the wait, the change is made without the lock.
    #[test]
    fn a_lock_held_too_long_is_waited_for_only_so_long() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("update-notice.json");
        let open = || {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path.with_extension("json.lock"))
                .unwrap()
        };
        let held = open();
        held.lock().unwrap();
        let started = Instant::now();
        assert!(!take_lock(&open()));
        assert!(started.elapsed() >= LOCK_WAIT);
        let kept = Kept::change(&path, |kept| kept.check = false);
        assert!(!kept.check);
        assert_eq!(Kept::read(&path), kept);
        drop(held);
        assert!(take_lock(&open()));
    }

    #[test]
    fn a_newer_release_shows_the_button_until_it_is_hidden() {
        // No notice, or one for this build: nothing to offer.
        assert!(check(Kept::default()).offer().is_none());
        let same = check(Kept {
            notice: Some(notice(BUILD_VERSION, "normal")),
            ..Kept::default()
        });
        assert!(same.offer().is_none());
        assert!(!same.shows_button());

        let mut newer = check(Kept {
            notice: Some(notice(NEWER, "normal")),
            ..Kept::default()
        });
        assert!(newer.offer().is_some());
        assert!(newer.shows_button());

        // Hidden for this release: Settings still offers it.
        newer.kept.hidden_version = Some(NEWER.to_owned());
        assert!(newer.offer().is_some());
        assert!(!newer.shows_button());
        // Hidden for an older release: a newer one shows it again.
        newer.kept.hidden_version = Some("1.0.0".to_owned());
        assert!(newer.shows_button());

        // A required update shows it even when hidden.
        let required = check(Kept {
            notice: Some(notice(NEWER, "required")),
            hidden_version: Some(NEWER.to_owned()),
            ..Kept::default()
        });
        assert!(required.shows_button());

        // The check off, here or for this start: nothing.
        let off = check(Kept {
            check: false,
            notice: Some(notice(NEWER, "normal")),
            ..Kept::default()
        });
        assert!(off.offer().is_none());
        let mut off_for_this_start = check(Kept {
            notice: Some(notice(NEWER, "normal")),
            ..Kept::default()
        });
        off_for_this_start.off_for_this_start = true;
        assert!(off_for_this_start.offer().is_none());
    }
}
