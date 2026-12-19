//! The Target Scheduler sync settings the registry stores for a catalog.

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(default)]
#[ts(rename = "TsSyncSettings")]
pub struct Settings {
    pub source_path: String,
    /// Automatically export local grade changes. Explicit Preview/Apply is separate.
    pub writeback: bool,
    pub on_open: bool,
    pub on_change: bool,
    /// Zero disables the schedule; change detection and on-open remain separate.
    pub interval_minutes: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source_path: String::new(),
            writeback: true,
            on_open: true,
            on_change: true,
            interval_minutes: 5,
        }
    }
}

impl Settings {
    pub fn validate(&self, catalog: &std::path::Path) -> Result<()> {
        anyhow::ensure!(
            self.interval_minutes <= 7 * 24 * 60,
            "Choose a TS sync interval from 0 to 10080 minutes. Zero disables scheduled sync."
        );
        let source = std::path::Path::new(&self.source_path);
        anyhow::ensure!(
            source.is_absolute(),
            "Choose an absolute Target Scheduler database path."
        );
        let same = source == catalog
            || std::fs::canonicalize(source)
                .ok()
                .zip(std::fs::canonicalize(catalog).ok())
                .is_some_and(|(source, catalog)| source == catalog);
        anyhow::ensure!(
            !same,
            "The TS sync file must be different from the PSF Guard catalog."
        );
        Ok(())
    }
}
