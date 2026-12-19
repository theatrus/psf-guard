//! One catalog: the database file a set of frames, plans and grades is in.

use std::fmt;

/// Which catalog a job, a pause or a cache belongs to: the normalized path
/// of its database file. Every context opened on one file has the same
/// key, and the key stays the same when a context is rebuilt or the
/// catalog is renamed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CatalogKey(String);

impl CatalogKey {
    /// The key of the catalog whose database file is at `database_path`.
    pub fn of(database_path: &str) -> Self {
        Self(
            psf_stacking::hosted::normalized(std::path::Path::new(database_path))
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// The key of an in-memory test catalog with slug `slug`: one per slug,
    /// since in-memory catalogs have no file.
    #[doc(hidden)]
    pub fn in_memory(slug: &str) -> Self {
        Self(format!(":memory:{slug}"))
    }

    /// The key a job registry stored, as [`Self::as_str`] gave it.
    pub fn from_registry(stored: &str) -> Self {
        Self(stored.to_owned())
    }

    /// The key as a string, as job registries store it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for CatalogKey {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for CatalogKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// The key is the database file's path, so it opens the file.
impl AsRef<std::path::Path> for CatalogKey {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

impl AsRef<std::ffi::OsStr> for CatalogKey {
    fn as_ref(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&self.0)
    }
}

impl fmt::Display for CatalogKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_of_one_file_have_one_key() {
        let plain = CatalogKey::of("/data/catalogs/main.sqlite");
        assert_eq!(CatalogKey::of("/data/catalogs/./main.sqlite"), plain);
        assert_eq!(CatalogKey::of("/data/other/../catalogs/main.sqlite"), plain);
        assert_ne!(CatalogKey::of("/data/catalogs/second.sqlite"), plain);
    }

    #[test]
    fn a_relative_path_is_made_absolute() {
        let key = CatalogKey::of("main.sqlite");
        assert!(std::path::Path::new(key.as_str()).is_absolute());
        assert!(key.ends_with("main.sqlite"));
    }

    #[test]
    fn in_memory_catalogs_are_apart() {
        assert_ne!(CatalogKey::in_memory("a"), CatalogKey::in_memory("b"));
    }
}
