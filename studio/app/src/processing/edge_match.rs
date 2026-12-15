//! Match at the edge, on a thread of its own.
//!
//! `psf_studio_scene::edge_match` renders parts of the picture several
//! times, with every stretch resolved from the whole image, which takes
//! seconds for a large picture. Studio runs it on a thread from a copy of
//! the document, and sets the Background it found when it ends, if the
//! layer still has its second stretch. It starts only when a person, or
//! an assistant, asks for it.

use super::Studio;
use psf_studio_scene::edge_match::{
    match_at_edge, match_at_edge_of_open_picture, EdgeMatch, CLOSE,
};
use psf_studio_scene::render::{FilesFolder, LayerFiles, NoFiles, RenderDocument, ResultsBeside};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// A match under way.
pub(super) struct EdgeMatching {
    /// The layer whose second stretch is matched.
    pub layer: Uuid,
    stop: AtomicBool,
    /// Set when the match has ended: what it measured, or why it did not.
    done: Mutex<Option<Result<EdgeMatch, String>>>,
    /// The picture the match was started for. When another picture is
    /// open by the time it ends, nothing is changed.
    picture: super::tools::PictureId,
}

/// What a match that ended says: the Background set, and how close the
/// layer then is to the picture beneath it.
pub(super) fn said(found: &EdgeMatch) -> String {
    let (beneath, layer) = (found.beneath * 100.0, found.layer * 100.0);
    if found.matched() {
        return format!(
            "Background set to {:.3}. Where the mask fades out, this layer and the picture beneath it are both at {beneath:.0}% brightness.",
            found.background
        );
    }
    let (how, try_next) = if found.layer < found.beneath {
        (
            "darker than",
            "Lower the first stretch, or raise the mask's Reach so the mask fades out in a brighter place.",
        )
    } else {
        (
            "brighter than",
            "Lower the mask's Reach so the mask fades out in a fainter place.",
        )
    };
    format!(
        "Background set to {:.3}, the end of its slider. Where the mask fades out, this layer is still {how} the picture beneath it: {layer:.0}% against {beneath:.0}%, and they match within {:.1}%. {try_next}",
        found.background,
        CLOSE * 100.0
    )
}

impl Studio {
    /// Whether a match is under way, and for which layer.
    pub(super) fn edge_matching(&self) -> Option<Uuid> {
        self.edge_match.as_ref().map(|run| run.layer)
    }

    /// Starts Match at the edge for `layer`. Refused, with the reason,
    /// while one is under way and for a picture with no store.
    pub(super) fn start_edge_match(&mut self, layer: Uuid) -> Result<(), String> {
        if self.edge_match.is_some() {
            return Err("Match at the edge is already under way.".to_string());
        }
        let Some(store) = self.store_path().map(std::path::Path::to_path_buf) else {
            return Err("Only a picture opened from a store can be measured.".to_string());
        };
        let second = self
            .document
            .second_stretch(layer)
            .ok_or("This layer does not show its input before the input's stretch.")?;
        if second.background.is_none() {
            return Err(
                "Match at the edge sets the Background of a Masked stretch. Choose Masked as the kind of this layer's Output stretch first."
                    .to_string(),
            );
        }
        if !second.masked {
            return Err("This layer has no mask, so it has no edge to match at.".to_string());
        }
        let document = self.document.clone();
        let files = self.layer_files_folder();
        // What the canvas has read from the whole image need not be read
        // again, once it has read all of it.
        let read = (self.whole_samples.is_none()
            && self.derive_tasks.is_empty()
            && self
                .base_bands
                .store
                .as_ref()
                .is_some_and(|store| !store.measuring_highlights()))
        .then(|| (self.base_bands.clone(), self.derived.clone()));
        let run = Arc::new(EdgeMatching {
            layer,
            stop: AtomicBool::new(false),
            done: Mutex::new(None),
            picture: self.picture_id(),
        });
        self.edge_match = Some(run.clone());
        self.edge_match_line = "Measuring the picture where the mask fades out…".to_string();
        std::thread::spawn(move || {
            let stopping = run.clone();
            let options = RenderDocument {
                stop: Some(psf_studio_core::tools::host::CancelSignal::new(move || {
                    stopping.stop.load(Ordering::Relaxed)
                })),
                ..RenderDocument::default()
            };
            let started = std::time::Instant::now();
            let result = match read {
                Some((bands, planes)) => {
                    match_at_edge_of_open_picture(&document, &bands, &planes, layer, &options)
                }
                None => {
                    let files: Box<dyn LayerFiles> = match files {
                        Some(folder) => Box::new(FilesFolder(folder)),
                        None => Box::new(NoFiles),
                    };
                    match_at_edge(
                        &document,
                        &store,
                        files.as_ref(),
                        &ResultsBeside(store.clone()),
                        layer,
                        &options,
                    )
                }
            };
            if super::timing() {
                eprintln!("edge match: {:.1} s", started.elapsed().as_secs_f64());
            }
            *run.done.lock().expect("edge match result") = Some(result);
        });
        Ok(())
    }

    /// Stops the match under way, if any. Nothing is changed.
    pub(super) fn stop_edge_match(&mut self) {
        if let Some(run) = &self.edge_match {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Takes in a match that ended: sets the Background it found, and
    /// says what it measured.
    pub(super) fn follow_edge_match(&mut self) {
        let Some(run) = self.edge_match.clone() else {
            return;
        };
        let Some(done) = run.done.lock().expect("edge match result").take() else {
            return;
        };
        self.edge_match = None;
        if run.picture != self.picture_id() {
            self.edge_match_line.clear();
            return;
        }
        self.edge_match_line = match done {
            Ok(found) => {
                if self
                    .document
                    .set_second_stretch_background(run.layer, found.background)
                {
                    self.refresh_canvas();
                    said(&found)
                } else {
                    "The layer no longer has a Masked stretch of its own, so nothing was changed."
                        .to_string()
                }
            }
            Err(reason) => format!("Not matched: {reason}."),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_says_what_it_set_and_what_is_left() {
        let found = EdgeMatch {
            background: 0.3324,
            was: 0.125,
            beneath: 0.449,
            layer: 0.4496,
            pixels: 48_830,
            tries: 5,
        };
        assert_eq!(
            said(&found),
            "Background set to 0.332. Where the mask fades out, this layer and the picture beneath it are both at 45% brightness."
        );
        let short = EdgeMatch {
            background: 0.5,
            layer: 0.26,
            ..found
        };
        assert!(said(&short).starts_with(
            "Background set to 0.500, the end of its slider. Where the mask fades out, this layer is still darker than the picture beneath it: 26% against 45%"
        ));
    }
}
