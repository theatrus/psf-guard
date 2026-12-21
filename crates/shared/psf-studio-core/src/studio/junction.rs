use super::StudioError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

/// What identifies one state of a file: enough to tell a real edit from a
/// file that was only touched or rewritten unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    /// The file's size in bytes.
    pub bytes: u64,
    /// The file's modification time, in nanoseconds since 1970.
    pub modified_nanos: u64,
    /// The SHA-256 hash of the file's content, in hexadecimal.
    pub sha256: String,
}

fn file_error(path: &Path) -> impl FnOnce(std::io::Error) -> StudioError + '_ {
    move |source| StudioError::File {
        path: path.to_path_buf(),
        source,
    }
}

/// The file's size in bytes and its modification time in nanoseconds
/// since 1970, without reading it: what tells that a file may have changed
/// before it is hashed.
pub fn size_and_time(path: &Path) -> Result<(u64, u64), StudioError> {
    let metadata = std::fs::metadata(path).map_err(file_error(path))?;
    let modified = metadata
        .modified()
        .map_err(file_error(path))?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
    Ok((metadata.len(), modified))
}

impl FileStamp {
    /// Reads the file once, in pieces, to stamp it. An intermediate image
    /// can be many gigabytes, so it is never held whole.
    ///
    /// The size and time are read before the content and again after it.
    /// A file an editor was still writing gives two different readings,
    /// and is read again, so a stamp never pairs one save's time with
    /// another save's content.
    pub fn of(path: &Path) -> Result<Self, StudioError> {
        let mut stamp = Self::of_once(path)?;
        for _ in 0..4 {
            if size_and_time(path)? == (stamp.bytes, stamp.modified_nanos) {
                break;
            }
            stamp = Self::of_once(path)?;
        }
        Ok(stamp)
    }

    fn of_once(path: &Path) -> Result<Self, StudioError> {
        let (bytes, modified_nanos) = size_and_time(path)?;
        let mut file = std::fs::File::open(path).map_err(file_error(path))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            let read = file.read(&mut buffer).map_err(file_error(path))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        let sha256 = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self {
            bytes,
            modified_nanos,
            sha256,
        })
    }
}

/// What stood at the end of a stage.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum JunctionState {
    /// The stage's own result is used. Every document written since file
    /// layers has this.
    #[default]
    Computed,
    /// The result was written out for an external editor, and the file
    /// was still as Studio wrote it.
    Exported {
        /// The exported file.
        path: PathBuf,
        /// The file as Studio wrote it.
        exported: FileStamp,
        /// A key for everything before the junction when the file was
        /// written.
        upstream: String,
    },
    /// The file came back changed, and stood for the stage's result.
    Edited {
        /// The edited file.
        path: PathBuf,
        /// The file as Studio wrote it.
        exported: FileStamp,
        /// The file as the editor saved it.
        edited: FileStamp,
        /// A key for everything before the junction when the file was
        /// written.
        upstream: String,
    },
}

/// The end of a stage, as documents written before file layers recorded
/// a picture edited in another app: the Finish stage's result was written
/// out for an editor, and the file the editor saved stood for it.
///
/// A picture edited in another app is now a layer that shows the file
/// ([`super::LayerSource::File`]). [`super::Document::from_json`] makes an
/// edited junction such a layer, so a junction in an open document is
/// always [`JunctionState::Computed`]. The record is kept so those
/// documents still load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Junction {
    /// The junction's state.
    #[serde(flatten)]
    pub state: JunctionState,
}

/// The command that opens `file` in an external editor.
///
/// `editor` is the application to use: on macOS an application's name, such
/// as "Adobe Photoshop 2026", or the path of its `.app`, and elsewhere a
/// program's path. With `None` the system's default application for the
/// file opens it. The command returns once the editor has been asked to
/// open the file; Studio does not wait for the editor to quit.
pub fn open_in_editor_command(editor: Option<&std::ffi::OsStr>, file: &Path) -> Command {
    if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        if let Some(editor) = editor {
            command.arg("-a").arg(editor);
        }
        command.arg(file);
        command
    } else if let Some(editor) = editor {
        let mut command = Command::new(editor);
        command.arg(file);
        command
    } else if cfg!(target_os = "windows") {
        let mut command = Command::new("cmd");
        // The empty string is the window title `start` expects first.
        command.args(["/C", "start", ""]).arg(file);
        command
    } else {
        let mut command = Command::new("xdg-open");
        command.arg(file);
        command
    }
}
