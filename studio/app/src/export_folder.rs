//! The folder a save dialog for an export opens in: the one a person last
//! exported to, kept in `export-folder.json` in Studio's settings folder.
//!
//! A picture's own files are in Studio's data folder, which is no place to
//! look for an export. Until a person has chosen a folder, a picture is
//! offered the Pictures folder and a workspace the Documents folder.

use super::servers;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The folder the last export was saved in.
    folder: Option<PathBuf>,
}

fn file() -> PathBuf {
    servers::settings_folder().join("export-folder.json")
}

fn read(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Kept>(&text).ok()?.folder
}

fn write(path: &Path, folder: &Path) -> std::io::Result<()> {
    if let Some(settings) = path.parent() {
        std::fs::create_dir_all(settings)?;
    }
    let text = serde_json::to_string_pretty(&Kept {
        folder: Some(folder.to_path_buf()),
    })?;
    // Written beside the file and renamed, so a stop part way leaves the
    // folder kept before.
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, path))
}

/// The folder to open: `last` while it is still a folder, else the first of
/// `usual` there is, else the folder Studio runs in.
fn choose(last: Option<PathBuf>, usual: impl IntoIterator<Item = Option<PathBuf>>) -> PathBuf {
    last.filter(|folder| folder.is_dir())
        .or_else(|| usual.into_iter().flatten().next())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// What kind of file a save dialog is for, which decides where it opens
/// before a person has exported anything.
#[derive(Clone, Copy)]
pub(super) enum Export {
    /// A picture, or one of its rows, as an image file.
    Picture,
    /// A picture as a workspace file.
    Workspace,
}

/// The folder a save dialog for an export opens in.
pub(super) fn folder(export: Export) -> PathBuf {
    let usual = match export {
        Export::Picture => [dirs::picture_dir(), dirs::document_dir(), dirs::home_dir()],
        Export::Workspace => [dirs::document_dir(), dirs::home_dir(), None],
    };
    choose(read(&file()), usual)
}

/// Keeps the folder of `saved`, the file a person chose in a save dialog,
/// as the one the next dialog opens in. A folder that cannot be kept
/// leaves the one kept before.
pub(super) fn remember(saved: &Path) {
    if let Some(folder) = saved.parent().filter(|folder| folder.is_dir()) {
        let _ = write(&file(), folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder last exported to is kept and read back, and is offered
    /// only while it is still there.
    #[test]
    fn the_last_export_folder_is_offered_while_it_is_there() {
        let here = tempfile::tempdir().unwrap();
        let kept = here.path().join("settings").join("export-folder.json");
        let pictures = here.path().join("Pictures");
        let chosen = here.path().join("Astro").join("Finished");
        std::fs::create_dir_all(&pictures).unwrap();
        std::fs::create_dir_all(&chosen).unwrap();

        // Nothing kept yet: the usual folder.
        assert_eq!(read(&kept), None);
        assert_eq!(choose(read(&kept), [Some(pictures.clone())]), pictures);

        write(&kept, &chosen).unwrap();
        assert_eq!(read(&kept), Some(chosen.clone()));
        assert_eq!(choose(read(&kept), [Some(pictures.clone())]), chosen);

        // The folder was deleted or its disk is not there: the usual one.
        std::fs::remove_dir_all(&chosen).unwrap();
        assert_eq!(choose(read(&kept), [Some(pictures.clone())]), pictures);

        // A file that is not the kept folder holds none.
        std::fs::write(&kept, "not json").unwrap();
        assert_eq!(read(&kept), None);
        // With no usual folder either, the folder Studio runs in.
        assert_eq!(choose(None, [None, None]), PathBuf::from("."));
        assert_eq!(choose(None, [None, Some(pictures.clone())]), pictures);
    }
}
