//! Where PSF Guard keeps files of its own: beside the database registry, and
//! in the cache folder. The server and backups both find them here. Each
//! file beside a registry named `config.json` has a fixed name; any other
//! registry's files take its stem as a prefix, so a test registry never
//! shares the real ones.

use std::path::{Path, PathBuf};

/// `name` beside `registry`: `name` itself beside `config.json`, else
/// `<stem>.<name>`.
fn beside(registry: &Path, name: &str) -> PathBuf {
    if registry.file_name().and_then(|name| name.to_str()) == Some("config.json") {
        return registry.with_file_name(name);
    }
    let stem = registry
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("config");
    registry.with_file_name(format!("{stem}.{name}"))
}

/// Director's store, which holds plans, rigs and collaboration records.
pub fn director_meta_path(registry: &Path) -> PathBuf {
    beside(registry, "director-meta.sqlite")
}

/// The fusion database, which holds the projects fused from several
/// catalogs.
pub fn fusion_path(registry: &Path) -> PathBuf {
    beside(registry, "fusion.sqlite")
}

/// The folder of the finished pictures that people added to projects.
pub fn finished_pictures_path(registry: &Path) -> PathBuf {
    beside(registry, "finished-pictures")
}

/// The collaboration credentials, which backups leave out unless asked to
/// keep secrets.
pub fn collaboration_credentials_path(registry: &Path) -> PathBuf {
    beside(registry, "collaboration-credentials.json")
}

/// The remote sync audit log below a cache folder.
pub fn remote_audit_path(cache_root: &Path) -> PathBuf {
    cache_root.join("remote-sync-audit.jsonl")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registry_named_config_json_keeps_fixed_names_and_others_take_their_stem() {
        let real = Path::new("/settings/config.json");
        assert_eq!(
            director_meta_path(real),
            Path::new("/settings/director-meta.sqlite")
        );
        assert_eq!(
            collaboration_credentials_path(real),
            Path::new("/settings/collaboration-credentials.json")
        );
        assert_eq!(fusion_path(real), Path::new("/settings/fusion.sqlite"));
        assert_eq!(
            finished_pictures_path(real),
            Path::new("/settings/finished-pictures")
        );
        let test = Path::new("/tmp/psf-guard-test.json");
        assert_eq!(
            finished_pictures_path(test),
            Path::new("/tmp/psf-guard-test.finished-pictures")
        );
        assert_eq!(
            fusion_path(test),
            Path::new("/tmp/psf-guard-test.fusion.sqlite")
        );
        assert_eq!(
            director_meta_path(test),
            Path::new("/tmp/psf-guard-test.director-meta.sqlite")
        );
        assert_eq!(
            collaboration_credentials_path(test),
            Path::new("/tmp/psf-guard-test.collaboration-credentials.json")
        );
    }
}
