//! Gaia DR4 for the open picture.
//!
//! Color calibration measures against the installed Gaia catalog whose
//! calibration stars go faintest. Seiza publishes Gaia DR4 to magnitude 20
//! one sky cell at a time, so the Color calibration step offers the cell
//! the open picture lies in: it checks what Seiza publishes for the cell,
//! shows the size, downloads the files into Studio's catalog folder, and
//! prepares the picture again so that it is calibrated against them.
//!
//! The check and the download each run on a thread of their own. Nothing
//! is read from Seiza until a person clicks.

use super::settings::{self, size_words};
use super::Studio;
use gpui::{div, prelude::*, AnyElement, Context};
use psf_studio_core::calibration::{picture_dr4_cells, standard_catalog_folder, GaiaSource};
use psf_studio_core::catalog_install::{self, Dr4Offer};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What a thread is doing for the open picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Work {
    /// Reading what Seiza publishes for the picture's sky cell.
    Check,
    /// Downloading the cell's files.
    Download,
}

/// How a thread's work ended.
#[derive(Debug)]
enum Ended {
    Checked(Dr4Offer),
    Installed,
    /// A person stopped it.
    Stopped,
    Failed(String),
}

/// Work under way, as its thread reports it.
#[derive(Debug, Default)]
struct Progress {
    line: String,
    /// The bytes downloaded and the bytes in all, when they are known.
    bytes: Option<(u64, u64)>,
    stopped: bool,
    end: Option<Ended>,
}

type Shared = Arc<Mutex<Progress>>;

fn is_stopped(shared: &Shared) -> bool {
    shared.lock().map_or(true, |progress| progress.stopped)
}

/// What Studio knows about Gaia DR4 for the open picture.
#[derive(Default)]
pub struct GaiaDr4 {
    /// The sources folder and the calibration note the rest was read for.
    read_for: Option<(PathBuf, String)>,
    /// The sky cells the picture touches. `None` when the sources keep no
    /// plate solve, or Studio reads another program's catalog folder.
    cells: Option<Vec<u16>>,
    /// What the last check found.
    offer: Option<Dr4Offer>,
    work: Option<(Work, Shared)>,
    /// Why the last check or download failed.
    failed: Option<String>,
}

/// A button of the Color calibration step's Gaia DR4 block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Check,
    /// Downloads this many bytes.
    Download(u64),
    Stop,
    CalibrateAgain,
}

impl Button {
    /// The button's name in the control commands.
    pub(super) fn key(&self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Download(_) => "download",
            Self::Stop => "stop",
            Self::CalibrateAgain => "calibrate_again",
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Check => "Check Gaia DR4".to_string(),
            Self::Download(bytes) => format!("Download Gaia DR4 ({})", size_words(*bytes)),
            Self::Stop => "Stop".to_string(),
            Self::CalibrateAgain => "Calibrate again".to_string(),
        }
    }
}

/// Work under way, as the step shows it.
#[derive(Clone, Copy, Debug)]
pub(super) struct UnderWay<'a> {
    pub work: Work,
    /// The thread's line of progress.
    pub line: &'a str,
    /// The bytes downloaded and the bytes in all, when they are known.
    pub bytes: Option<(u64, u64)>,
}

/// What the Color calibration step shows about Gaia DR4, for a picture
/// that touches the sky cells `cells`: a sentence, and the button under
/// it when there is something to do. `work` is the work under way, `offer`
/// what the last check found, and `failed` why the last check or download
/// failed. `preparing` is true while Studio prepares the picture, which
/// calibrates it.
pub(super) fn shown(
    cells: &[u16],
    offer: Option<&Dr4Offer>,
    work: Option<UnderWay<'_>>,
    failed: Option<&str>,
    preparing: bool,
) -> (String, Option<Button>) {
    const CROSSES: &str = "Seiza publishes Gaia DR4 in sky cells, and this picture crosses the edge of one, so Gaia DR4 cannot calibrate it yet.";
    match work {
        Some(UnderWay {
            work: Work::Check, ..
        }) => {
            return (
                "Checking what Seiza publishes for this part of the sky…".to_string(),
                Some(Button::Stop),
            );
        }
        Some(UnderWay {
            work: Work::Download,
            line,
            bytes,
        }) => {
            let line = match bytes {
                Some((done, total)) => {
                    format!("{line} {} of {}", size_words(done), size_words(total))
                }
                None => line.to_string(),
            };
            return (line, Some(Button::Stop));
        }
        None => {}
    }
    if cells.len() != 1 {
        return (CROSSES.to_string(), None);
    }
    if let Some(why) = failed {
        return (
            format!("Gaia DR4 was not downloaded: {why}"),
            Some(Button::Check),
        );
    }
    match offer {
        None => (
            "Gaia DR4 lists fainter stars than Gaia photometry, so calibration can measure many more stars on this picture. Seiza publishes it one part of the sky at a time.".to_string(),
            Some(Button::Check),
        ),
        Some(Dr4Offer::Download { .. }) => {
            let bytes = offer.map_or(0, Dr4Offer::bytes);
            (
                format!(
                    "Gaia DR4 for this part of the sky is a {} download from Seiza, checked against Seiza's manifest.",
                    size_words(bytes)
                ),
                Some(Button::Download(bytes)),
            )
        }
        Some(Dr4Offer::Installed(_)) if preparing => (
            "Gaia DR4 is installed for this part of the sky. Studio is calibrating this picture again.".to_string(),
            None,
        ),
        Some(Dr4Offer::Installed(_)) => (
            "Gaia DR4 is installed for this part of the sky. Calibrate again to measure against it.".to_string(),
            Some(Button::CalibrateAgain),
        ),
        Some(Dr4Offer::NotPublished(_)) => (
            "Seiza has not published Gaia DR4 for this part of the sky yet.".to_string(),
            None,
        ),
        Some(Dr4Offer::CrossesCells(_)) => (CROSSES.to_string(), None),
    }
}

impl Studio {
    /// Reads the open picture's sky cells when the picture or its
    /// calibration changed, and takes the result of a check or a download
    /// that ended.
    pub(super) fn follow_gaia_dr4(&mut self) {
        let now = self.store_path().map(|store| {
            (
                psf_studio_core::tools::host::sources_folder(store),
                self.band_info.calibration.clone(),
            )
        });
        if now != self.gaia_dr4.read_for {
            let same_picture = matches!(
                (&now, &self.gaia_dr4.read_for),
                (Some(now), Some(before)) if now.0 == before.0
            );
            if !same_picture {
                // Work for the picture shown before is not this picture's.
                if let Some((_, shared)) = self.gaia_dr4.work.take() {
                    shared.lock().expect("Gaia DR4 progress").stopped = true;
                }
                self.gaia_dr4.offer = None;
                self.gaia_dr4.failed = None;
            }
            // A download goes to Studio's own catalog folder, which
            // calibration reads unless it reads a PSF Guard server's
            // folder in place.
            self.gaia_dr4.cells = now
                .as_ref()
                .filter(|_| settings::photometry_source() == GaiaSource::Standard)
                .and_then(|(folder, _)| picture_dr4_cells(folder).ok());
            self.gaia_dr4.read_for = now;
        }
        let ended = self
            .gaia_dr4
            .work
            .as_ref()
            .and_then(|(_, shared)| shared.lock().expect("Gaia DR4 progress").end.take());
        let Some(ended) = ended else {
            return;
        };
        self.gaia_dr4.work = None;
        match ended {
            Ended::Checked(offer) => self.gaia_dr4.offer = Some(offer),
            Ended::Installed => {
                if let Some(Dr4Offer::Download { cell, .. }) = self.gaia_dr4.offer {
                    self.gaia_dr4.offer = Some(Dr4Offer::Installed(cell));
                }
                self.say("Gaia DR4 is installed for this picture. Calibrating it again.");
                self.run_tools_of(true);
            }
            Ended::Stopped => self.say("Stopped."),
            Ended::Failed(why) => self.gaia_dr4.failed = Some(why),
        }
    }

    /// Starts a check or a download for the open picture on a thread of
    /// its own.
    fn start_gaia_dr4(&mut self, work: Work) {
        if self.gaia_dr4.work.is_some() {
            return;
        }
        let Some(cells) = self.gaia_dr4.cells.clone() else {
            return;
        };
        let names = match (work, &self.gaia_dr4.offer) {
            (Work::Download, Some(offer)) => offer.names(),
            _ => Vec::new(),
        };
        if work == Work::Download && names.is_empty() {
            return;
        }
        let shared: Shared = Arc::new(Mutex::new(Progress {
            line: "Starting…".to_string(),
            ..Progress::default()
        }));
        self.gaia_dr4.failed = None;
        self.gaia_dr4.work = Some((work, shared.clone()));
        std::thread::spawn(move || {
            use psf_studio_core::run_download::until_stopped;
            let folder = standard_catalog_folder();
            let job = || -> Result<Ended, String> {
                match work {
                    Work::Check => {
                        let listed = until_stopped(catalog_install::dr4_published(&cells), || {
                            is_stopped(&shared)
                        })?;
                        Ok(match listed {
                            Some(listed) => Ended::Checked(Dr4Offer::of(&cells, &listed?, &folder)),
                            None => Ended::Stopped,
                        })
                    }
                    Work::Download => {
                        let heard = |shared: &Shared| {
                            let shared = shared.clone();
                            move |event| {
                                if let Some((line, bytes)) = catalog_install::progress_of(&event) {
                                    let mut progress = shared.lock().expect("Gaia DR4 progress");
                                    progress.line = line;
                                    progress.bytes = bytes;
                                }
                            }
                        };
                        let done = until_stopped(
                            catalog_install::install_named(
                                &names,
                                &folder,
                                heard(&shared),
                                heard(&shared),
                            ),
                            || is_stopped(&shared),
                        )?;
                        Ok(match done {
                            Some(done) => {
                                done?;
                                Ended::Installed
                            }
                            None => Ended::Stopped,
                        })
                    }
                }
            };
            // Work that panics ends with an error, so it can be tried again.
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                .unwrap_or_else(|_| Err("it stopped unexpectedly".to_string()))
                .unwrap_or_else(Ended::Failed);
            // A person's Stop is the reason, whatever the download said as
            // it was dropped.
            let end = match end {
                Ended::Failed(_) if is_stopped(&shared) => Ended::Stopped,
                end => end,
            };
            shared.lock().expect("Gaia DR4 progress").end = Some(end);
        });
    }

    fn gaia_dr4_click(&mut self, button: &Button) {
        match button {
            Button::Check => self.start_gaia_dr4(Work::Check),
            Button::Download(_) => self.start_gaia_dr4(Work::Download),
            Button::Stop => {
                if let Some((_, shared)) = &self.gaia_dr4.work {
                    shared.lock().expect("Gaia DR4 progress").stopped = true;
                }
            }
            Button::CalibrateAgain => self.run_tools_of(true),
        }
    }

    /// What the Color calibration step shows about Gaia DR4 for the open
    /// picture: a sentence and the button under it. Nothing when the
    /// picture is calibrated against Gaia DR4 already, when it has no
    /// plate solve, or when Settings must install a catalog first.
    fn gaia_dr4_shown(&self) -> Option<(String, Option<Button>)> {
        let note = &self.band_info.calibration;
        let cells = self.gaia_dr4.cells.as_deref()?;
        if note.is_empty()
            || note.contains("Gaia DR4 stars")
            || self.calibration_needs_settings(note)
        {
            return None;
        }
        let work = self.gaia_dr4.work.as_ref().map(|(work, shared)| {
            let progress = shared.lock().expect("Gaia DR4 progress");
            (*work, progress.line.clone(), progress.bytes)
        });
        Some(shown(
            cells,
            self.gaia_dr4.offer.as_ref(),
            work.as_ref().map(|(work, line, bytes)| UnderWay {
                work: *work,
                line,
                bytes: *bytes,
            }),
            self.gaia_dr4.failed.as_deref(),
            self.is_running() || self.store_opening.is_some(),
        ))
    }

    /// The Color calibration step's Gaia DR4 block, under its calibration
    /// note.
    pub(super) fn gaia_dr4_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (words, button) = self.gaia_dr4_shown()?;
        let block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::note(words))
            .when_some(button, |block, button| {
                block.child(Self::actions().child(Self::act(
                    button.label(),
                    "calibration-gaia-dr4",
                    false,
                    cx,
                    move |this| this.gaia_dr4_click(&button),
                )))
            });
        Some(block.into_any_element())
    }

    /// The Gaia DR4 block for the control socket: what it shows and its
    /// button. With `action`, the button is clicked first: `check`,
    /// `download`, `stop` or `calibrate_again`, when the block shows that
    /// button.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_gaia_dr4(&mut self, params: &Value) -> Result<Value, String> {
        self.follow_gaia_dr4();
        if let Some(action) = params["action"].as_str() {
            let button = self.gaia_dr4_shown().and_then(|(_, button)| button);
            match button {
                Some(button) if button.key() == action => self.gaia_dr4_click(&button),
                _ => {
                    return Err(format!(
                        "the Color calibration step does not offer {action} now"
                    ));
                }
            }
        }
        let shown = self.gaia_dr4_shown();
        let button = shown.as_ref().and_then(|(_, button)| button.clone());
        Ok(json!({
            "shown": shown.is_some(),
            "words": shown.as_ref().map(|(words, _)| words.clone()),
            "button": button.as_ref().map(Button::key),
            "button_label": button.as_ref().map(Button::label),
            "cells": self.gaia_dr4.cells,
            "working": self.gaia_dr4.work.as_ref().map(|(work, _)| match work {
                Work::Check => "check",
                Work::Download => "download",
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::catalog_install::{Dr4RegionalFile, Dr4RegionalKind};

    fn download() -> Dr4Offer {
        let file = |kind, name: &str, bytes| Dr4RegionalFile {
            pixel: 211,
            kind,
            name: name.to_string(),
            bytes,
            max_g: Some(20),
        };
        Dr4Offer::Download {
            cell: 211,
            files: vec![
                file(Dr4RegionalKind::Science, "science.bin", 200_000_000),
                file(Dr4RegionalKind::Xp, "xp.bin", 13_000_000),
            ],
        }
    }

    #[test]
    fn the_step_shows_what_can_be_done_about_gaia_dr4() {
        // Before a check: why, and the button that checks.
        let (words, button) = shown(&[211], None, None, None, false);
        assert!(words.starts_with("Gaia DR4 lists fainter stars"), "{words}");
        assert_eq!(button, Some(Button::Check));
        assert_eq!(Button::Check.label(), "Check Gaia DR4");

        // A check found files: their size is in the sentence and on the
        // button before anything is downloaded.
        let offer = download();
        let (words, button) = shown(&[211], Some(&offer), None, None, false);
        assert_eq!(
            words,
            "Gaia DR4 for this part of the sky is a 213 MB download from Seiza, checked against Seiza's manifest."
        );
        assert_eq!(button, Some(Button::Download(213_000_000)));
        assert_eq!(button.unwrap().label(), "Download Gaia DR4 (213 MB)");

        // While it downloads: the line, the bytes, and Stop.
        let work = Some(UnderWay {
            work: Work::Download,
            line: "Downloading science.bin…",
            bytes: Some((50_000_000, 200_000_000)),
        });
        assert_eq!(
            shown(&[211], Some(&offer), work, None, false),
            (
                "Downloading science.bin… 50 MB of 200 MB".to_string(),
                Some(Button::Stop)
            )
        );
        let checking = UnderWay {
            work: Work::Check,
            line: "Starting…",
            bytes: None,
        };
        let checking = shown(&[211], None, Some(checking), None, false);
        assert_eq!(checking.1, Some(Button::Stop));

        // Installed: the picture is calibrated again to use it.
        let installed = Dr4Offer::Installed(211);
        let (words, button) = shown(&[211], Some(&installed), None, None, false);
        assert!(words.contains("Calibrate again"), "{words}");
        assert_eq!(button, Some(Button::CalibrateAgain));
        // After a download Studio calibrates by itself: no button then.
        let (words, button) = shown(&[211], Some(&installed), None, None, true);
        assert!(
            words.ends_with("Studio is calibrating this picture again."),
            "{words}"
        );
        assert_eq!(button, None);

        // Nothing to do: the cell is not published, or the picture crosses
        // a cell edge, which needs no check to know.
        let none = Dr4Offer::NotPublished(211);
        let (words, button) = shown(&[211], Some(&none), None, None, false);
        assert_eq!(
            words,
            "Seiza has not published Gaia DR4 for this part of the sky yet."
        );
        assert_eq!(button, None);
        let (words, button) = shown(&[162, 211], None, None, None, false);
        assert!(words.contains("crosses the edge"), "{words}");
        assert_eq!(button, None);

        // A failure says why and can be tried again.
        let (words, button) = shown(&[211], Some(&offer), None, Some("no network"), false);
        assert_eq!(words, "Gaia DR4 was not downloaded: no network");
        assert_eq!(button, Some(Button::Check));
    }
}
