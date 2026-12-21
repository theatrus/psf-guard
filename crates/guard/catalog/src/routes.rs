//! The catalog's routes. Each takes the catalog in the route's `{db_id}`
//! segment as a [`crate::organized::RouteCatalog`], or, for imports and
//! exports, an [`crate::import_host::ImportRouteCatalog`] or
//! [`crate::export_job::ExportRouteCatalog`].

pub mod annotated;
pub mod astrobin;
pub mod astrometry;
pub mod cache;
pub mod calibration;
pub mod comets;
pub mod export;
pub mod image_files;
pub mod images;
pub mod import;
pub mod imported_copies;
pub mod newest_lights;
pub mod overview;
pub mod projects;
pub mod quality_scans;
pub mod renamed_lights;
pub mod scheduler;
pub mod sequence;

/// A project's name for display. The old behavior prefixed EVERY project
/// with its profile id whenever two profiles existed — and scheduler
/// databases carry no friendly profile names, so users saw their projects
/// "renamed" to raw GUIDs. A short tag now appears only when the same
/// project name exists under more than one profile.
pub fn display_project_name(
    name: &str,
    profile_id: &str,
    ambiguous: &std::collections::HashSet<String>,
) -> String {
    if ambiguous.contains(name) {
        let tag: String = profile_id.chars().take(8).collect();
        format!("{name} \u{00b7} {tag}")
    } else {
        name.to_string()
    }
}

/// The `nights` query value as a night split, or none when it is absent or
/// not one the catalog knows.
pub fn nights_view(raw: Option<&str>) -> Option<psf_stacking::calibration::LightNightSplit> {
    raw.and_then(|text| {
        text.parse::<psf_stacking::calibration::LightNightSplit>()
            .ok()
    })
}
