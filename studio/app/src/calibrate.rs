//! Color calibration while a picture's store is prepared.
//!
//! Every preparation in this program (stack files, a server's target, Run
//! tools) calibrates through [`calibrate`], so there is one place that
//! decides what a document's Color calibration step does here.

use crate::studio_model::Document;
use psf_studio_core::channels::RegisteredChannels;
use psf_studio_core::prepare::Calibration;
use std::path::Path;

/// Calibrates the registered red, green and blue of `picture`, whose
/// sources folder is `folder`, and says what was done.
///
/// A document that does not ask for calibration gets none. Calibration
/// against Gaia is not built into PSF Studio yet, so a document that asks
/// for it is prepared with its colors as stacked, and the record beside
/// the store says why.
pub(super) fn calibrate(
    picture: &Document,
    _channels: &mut RegisteredChannels,
    _folder: &Path,
) -> Calibration {
    if !super::open::wants_calibration(picture) {
        return Calibration::NotAsked;
    }
    Calibration::Skipped {
        why: "PSF Studio does not calibrate colors against Gaia yet".into(),
    }
}
