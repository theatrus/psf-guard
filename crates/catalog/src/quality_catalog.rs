//! A catalog whose frames the quality work measures.

use psf_stacking::concurrency::LiveSetting;

use crate::organized::OrganizedCatalog;
use crate::quality_backfill::SharedQualityBackfill;

/// A catalog with what the quality scans need: its files, spatial metrics
/// and organization lock, the record of its quality analysis, and the
/// Settings that choose what is scanned.
pub trait QualityCatalog: OrganizedCatalog {
    /// Where the catalog's database-wide quality analysis stands.
    fn quality_backfill(&self) -> &SharedQualityBackfill;
    /// Scan frames that arrive by sync, upload or automatic import.
    fn analyze_new_frames(&self) -> &LiveSetting;
    /// Measure quality on calibrated copies instead of raw files.
    fn scan_calibrated_copies(&self) -> &LiveSetting;
}

impl<T: QualityCatalog + ?Sized> QualityCatalog for std::sync::Arc<T> {
    fn quality_backfill(&self) -> &SharedQualityBackfill {
        (**self).quality_backfill()
    }
    fn analyze_new_frames(&self) -> &LiveSetting {
        (**self).analyze_new_frames()
    }
    fn scan_calibrated_copies(&self) -> &LiveSetting {
        (**self).scan_calibrated_copies()
    }
}
