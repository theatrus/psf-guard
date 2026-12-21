//! The filters each rig's images are taken through, which a person sets for
//! the rig. Frames record a filter's name, such as `R`, and not its maker,
//! which color calibration needs to predict the colors of stars.
//!
//! The setting changes no pixel of a stack: a stack's header records it, and
//! a stack built before the setting was made keeps its identity.

use crate::frame_headers::FrameMeta;
use psf_studio_core::filter_sets::FilterSets;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, RwLock};

/// One rig's filters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RigFilters {
    /// The rig's name when the setting was saved, to name it when no open
    /// catalog holds the rig.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub sets: FilterSets,
}

static SETTINGS: LazyLock<RwLock<Arc<BTreeMap<String, RigFilters>>>> =
    LazyLock::new(|| RwLock::new(Arc::new(BTreeMap::new())));

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Settings one test put in force for itself.
    static TEST_SETTINGS: std::cell::RefCell<Option<Arc<BTreeMap<String, RigFilters>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Put each rig's filters in force, by rig UUID.
pub fn configure(settings: BTreeMap<String, RigFilters>) {
    *SETTINGS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(settings);
}

/// Put settings in force for the calling test's thread alone, or `None` to
/// go back to the process's.
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_settings(settings: Option<BTreeMap<String, RigFilters>>) {
    TEST_SETTINGS.with(|slot| *slot.borrow_mut() = settings.map(Arc::new));
}

fn settings() -> Arc<BTreeMap<String, RigFilters>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(settings) = TEST_SETTINGS.with(|slot| slot.borrow().clone()) {
        return settings;
    }
    SETTINGS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The filters set for the rig `meta` was taken with. Empty when none are.
pub fn for_frame(meta: &FrameMeta) -> FilterSets {
    settings()
        .get(&super::rules::light_rig_uuid(meta))
        .map(|filters| filters.sets.known())
        .unwrap_or_default()
}

/// The filters set for the rig of the frame at `path`, from one header
/// read. `None` when none are set, and for a header that cannot be read. No
/// file is read when no rig has filters.
pub fn for_path(path: &Path) -> Option<FilterSets> {
    if settings().is_empty() {
        return None;
    }
    let meta = crate::frame_headers::read_frame_meta(path);
    if !meta.readable {
        return None;
    }
    Some(for_frame(&meta)).filter(|sets| !sets.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_has_the_filters_of_its_own_rig() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("light.fits");
        crate::test_support::write_test_fits(&path, "LIGHT", 1);
        let chroma = FilterSets {
            lrgb: Some("chroma".into()),
            narrowband: Some("chroma_3nm".into()),
        };
        let uuid =
            super::super::rules::light_rig_uuid(&crate::frame_headers::read_frame_meta(&path));
        let with = |uuid: &str| {
            set_test_settings(Some(BTreeMap::from([(
                uuid.to_string(),
                RigFilters {
                    name: None,
                    sets: chroma.clone(),
                },
            )])));
            for_path(&path)
        };
        assert_eq!(with("another-rig"), None);
        assert_eq!(with(&uuid), Some(chroma.clone()));
        assert_eq!(for_path(&folder.path().join("missing.fits")), None);
        set_test_settings(None);
    }
}
