//! A picture as one file: a stand-alone workspace.
//!
//! A workspace file (`NAME.psfstudio`) holds what is needed to open a
//! picture on another computer with no PSF Guard server: its document, its
//! history, the files its file layers show, the picture's link to a server
//! when it has one, and the channel stacks it was made from. It holds none
//! of what Studio works out from them: the tile store and the tools'
//! results are made again where the workspace is imported.
//!
//! A picture Studio stacked from light frames also brings the record of
//! its stacking: the folders it reads and how its last run went. It brings
//! no light frame, calibration frame or master. Where the workspace is
//! imported, Setup shows the record, and the stacks can be updated once
//! the folders it lists are folders of that computer.
//!
//! The file is an uncompressed tar archive. Its entries are:
//!
//! | Entry | Kind | What it is |
//! |---|---|---|
//! | `document.json` | `document` | The document. |
//! | `history.gz` | `history` | The document's history, when there is one. |
//! | `snapshots.json` | `snapshots` | The picture's snapshots, when it has any. |
//! | `server.json` | `server-link` | The picture's link to a server, when it has one. |
//! | `files/<sha256>.<ext>` | `layer-file` | A file a file layer shows. |
//! | `sources/sources.json` | `sources-list` | The list of the stacks. |
//! | `sources/<job>-<group>.fits` or `.xisf` | `stack` | One channel stack, in its own container. |
//! | `sources/<job>-<group>-clipped.fits` | `clipping-map` | A stack's clipping map. |
//! | `sources/<name>.json` | `source-record` | Another record of the sources folder, such as a plate solve or a stack's coverage and rejection maps (`<job>-<group>-maps.json`). |
//! | `stacking/<name>.json` | `stacking-record` | A record of the picture's stacking from light frames: the folders it reads, and how its last run went. |
//! | `manifest.json` | | The manifest, last. |
//!
//! The manifest gives the format's name and version, the picture's name,
//! and each entry's path, kind, size in bytes and SHA-256. It is the last
//! entry, so a workspace is written in one pass: each file is hashed as it
//! is copied in. An import copies each entry out the same way, to a
//! temporary folder in the pictures folder, checks every entry against the
//! manifest, and only then moves the picture's files into place.

use crate::prepare::{
    clipped_file_name, is_xisf_path, stack_file_name, stack_maps_path_beside, stacks_of_sources,
    write_atomically, xisf_stack_file_name, PATHS_FILE, SOURCES_FILE,
};
use crate::studio::{layer_files_folder, Document};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

/// A workspace file's extension.
pub const EXTENSION: &str = "psfstudio";
/// The format's name, as the manifest gives it.
pub const FORMAT: &str = "psf-studio-workspace";
/// The newest format version this build reads. It writes this one for a
/// workspace that holds snapshots, and [`VERSION_BEFORE_SNAPSHOTS`] for one
/// that holds none, which a build from before snapshots still reads.
pub const VERSION: u32 = 2;
/// The format version without snapshots.
pub const VERSION_BEFORE_SNAPSHOTS: u32 = 1;
/// The manifest's entry.
pub const MANIFEST: &str = "manifest.json";
/// The file an import writes in the new picture's sources folder, which says
/// the picture came from a workspace: `{"workspace": NAME}`. It is not an
/// entry of a workspace.
pub const IMPORTED_FILE: &str = "imported.json";

const DOCUMENT: &str = "document.json";
const HISTORY: &str = "history.gz";
const SNAPSHOTS: &str = "snapshots.json";
const SERVER_LINK: &str = "server.json";
const FILES: &str = "files";
const SOURCES: &str = "sources";
const STACKING: &str = "stacking";

/// The folder beside a picture's store where Studio keeps the picture's
/// stacking from light frames: its records, which a workspace brings, and
/// its index, masters, stacks and checkpoints, which it does not.
pub fn stacking_folder(store: &Path) -> PathBuf {
    store.with_extension(STACKING)
}

/// What an entry of a workspace is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    /// The document.
    Document,
    /// The document's history.
    History,
    /// The picture's snapshots.
    Snapshots,
    /// The picture's link to its document on a PSF Guard server.
    ServerLink,
    /// A file a file layer shows.
    LayerFile,
    /// The list of the picture's stacks.
    SourcesList,
    /// One channel stack.
    Stack,
    /// A stack's clipping map.
    ClippingMap,
    /// Another record of the sources folder, such as a plate solve.
    SourceRecord,
    /// A record of the picture's stacking from light frames.
    StackingRecord,
    /// A kind a newer build writes and this one does not know. Its
    /// manifest is still read, so the version it gives can be reported.
    #[serde(other)]
    Other,
}

/// One entry, as the manifest lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The entry's path in the workspace, with `/` between its parts.
    pub path: String,
    pub kind: EntryKind,
    /// The entry's size in bytes.
    pub bytes: u64,
    /// The SHA-256 of the entry's content, in hexadecimal.
    pub sha256: String,
}

/// A workspace's manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: String,
    /// The format version the workspace was written with.
    pub version: u32,
    /// The picture's name.
    pub name: String,
    /// Every entry but the manifest, in the order they were written.
    pub entries: Vec<Entry>,
}

impl Manifest {
    /// The size of every entry together, in bytes.
    pub fn bytes(&self) -> u64 {
        self.entries.iter().map(|entry| entry.bytes).sum()
    }
}

/// Where an entry's content comes from.
#[derive(Clone, Debug)]
pub enum Content {
    /// A file, copied in as it is read.
    File(PathBuf),
    /// Bytes held in memory: a small record.
    Bytes(Vec<u8>),
}

/// One file to put in a workspace.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: EntryKind,
    /// The entry's path in the workspace.
    pub path: String,
    pub content: Content,
}

/// How a long export or import says how far it has got, and learns that a
/// person stopped it.
pub struct Watch<'a> {
    /// Called with the entry in hand, the bytes copied so far and the bytes
    /// in all, when the total is known.
    pub progress: &'a dyn Fn(&str, u64, Option<u64>),
    /// Whether the work was stopped.
    pub stopped: &'a dyn Fn() -> bool,
}

impl Watch<'_> {
    /// A watch that reports nothing and never stops.
    pub fn none() -> Watch<'static> {
        Watch {
            progress: &|_, _, _| {},
            stopped: &|| false,
        }
    }
}

/// The history beside a document: `Iris.json` has `Iris.history.gz`.
pub fn history_path(document: &Path) -> PathBuf {
    document.with_extension("history.gz")
}

/// The snapshots beside a document: `Iris.json` has `Iris.snapshots.json`.
pub fn snapshots_path(document: &Path) -> PathBuf {
    document.with_extension("snapshots.json")
}

/// The link to a server beside a document: `Iris.json` has
/// `Iris.server.json`.
pub fn server_link_path(document: &Path) -> PathBuf {
    document.with_extension("server.json")
}

fn hex(hash: impl AsRef<[u8]>) -> String {
    hash.as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether an entry's path stays inside the folder it is copied to: it is
/// relative, has no `..` or `.` part and no empty part, and no backslash or
/// drive, which another system would read as a way out.
fn stays_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && !path.contains('\0')
        && path.split('/').all(|part| !part.is_empty())
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// What a picture's workspace holds: the picture's name, and its files.
/// `document` is the picture's document as saved, and `store` its tile
/// store, whose sources folder lists the stacks.
pub fn picture_items(document: &Path, store: &Path) -> Result<(String, Vec<Item>)> {
    let text = std::fs::read_to_string(document)
        .with_context(|| format!("reading {}", document.display()))?;
    let parsed =
        Document::from_json(&text).with_context(|| format!("reading {}", document.display()))?;
    let mut items = vec![Item {
        kind: EntryKind::Document,
        path: DOCUMENT.to_string(),
        content: Content::Bytes(text.into_bytes()),
    }];
    let history = history_path(document);
    if history.is_file() {
        items.push(Item {
            kind: EntryKind::History,
            path: HISTORY.to_string(),
            content: Content::File(history),
        });
    }
    let snapshots = snapshots_path(document);
    if snapshots.is_file() {
        items.push(Item {
            kind: EntryKind::Snapshots,
            path: SNAPSHOTS.to_string(),
            content: Content::File(snapshots),
        });
    }
    let link = server_link_path(document);
    if link.is_file() {
        items.push(Item {
            kind: EntryKind::ServerLink,
            path: SERVER_LINK.to_string(),
            content: Content::File(link),
        });
    }
    // Each file once, however many layers show it: the files of the file
    // layers, and the reference image of a background extraction.
    let folder = layer_files_folder(document);
    let mut stored: Vec<String> = Vec::new();
    for (reader, file) in parsed.kept_files() {
        let name = file.stored_name();
        if stored.contains(&name) {
            continue;
        }
        let path = folder.join(&name);
        if !path.is_file() {
            bail!(
                "the file {reader} reads, {}, is not in {}",
                file.name,
                folder.display()
            );
        }
        items.push(Item {
            kind: EntryKind::LayerFile,
            path: format!("{FILES}/{name}"),
            content: Content::File(path),
        });
        stored.push(name);
    }
    // The stacks, each under the name a sources folder gives a stack it
    // holds itself, so the imported folder needs no list of paths.
    let sources = crate::tools::host::sources_folder(store);
    let listing = sources.join(SOURCES_FILE);
    let list = std::fs::read(&listing).with_context(|| {
        format!(
            "reading {}: the picture's stacks are not listed",
            listing.display()
        )
    })?;
    let records: Vec<serde_json::Value> =
        serde_json::from_slice(&list).with_context(|| format!("reading {}", listing.display()))?;
    items.push(Item {
        kind: EntryKind::SourcesList,
        path: format!("{SOURCES}/{SOURCES_FILE}"),
        content: Content::Bytes(list),
    });
    let stacks = stacks_of_sources(&sources)?;
    for (record, stack) in records.iter().zip(&stacks) {
        let job = record["job_id"].as_str().unwrap_or_default();
        let group = record["group_index"].as_u64().unwrap_or(0);
        if !stays_inside(job) || job.contains('/') {
            bail!("{} lists a stack named {job:?}", listing.display());
        }
        if !stack.path.is_file() {
            bail!(
                "the stack {} is not there any more: a workspace holds the picture's stacks",
                stack.path.display()
            );
        }
        items.push(Item {
            kind: EntryKind::Stack,
            path: format!(
                "{SOURCES}/{}",
                if is_xisf_path(&stack.path) {
                    xisf_stack_file_name(job, group)
                } else {
                    stack_file_name(job, group)
                }
            ),
            content: Content::File(stack.path.clone()),
        });
        if let Some(clipping) = stack.clipping.as_ref().filter(|path| path.is_file()) {
            items.push(Item {
                kind: EntryKind::ClippingMap,
                path: format!("{SOURCES}/{}", clipped_file_name(job, group)),
                content: Content::File(clipping.clone()),
            });
        }
        // The coverage and rejection maps kept beside a stack read in
        // place. A downloaded stack's are in the folder, and are among its
        // other records.
        let maps = stack_maps_path_beside(&stack.path);
        if maps.is_file() && maps.parent() != Some(sources.as_path()) {
            let name = stack_maps_path_beside(Path::new(&stack_file_name(job, group)));
            items.push(Item {
                kind: EntryKind::SourceRecord,
                path: format!("{SOURCES}/{}", name.display()),
                content: Content::File(maps),
            });
        }
    }
    // The folder's other records, such as the first stack's plate solve.
    // The list of paths is left out: it says where the stacks are on this
    // computer.
    let mut records: Vec<PathBuf> = std::fs::read_dir(&sources)
        .with_context(|| format!("reading {}", sources.display()))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                && path.file_name().is_some_and(|name| {
                    name != SOURCES_FILE
                        && name != PATHS_FILE
                        && name != IMPORTED_FILE
                        && name.to_str().is_some()
                })
        })
        .collect();
    records.sort();
    for record in records {
        let name = record
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a name checked above")
            .to_string();
        if !stays_inside(&name) {
            continue;
        }
        items.push(Item {
            kind: EntryKind::SourceRecord,
            path: format!("{SOURCES}/{name}"),
            content: Content::File(record),
        });
    }
    // The records of a picture stacked from light frames: the JSON files
    // at the top of its stacking folder. The folders inside it hold the
    // index, the masters, the stacks and the checkpoints, which are made
    // again from the frames.
    let mut records: Vec<(String, PathBuf)> = std::fs::read_dir(stacking_folder(store))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| Some((path.file_name()?.to_str()?.to_string(), path)))
        .filter(|(name, _)| stays_inside(name))
        .collect();
    records.sort();
    for (name, record) in records {
        items.push(Item {
            kind: EntryKind::StackingRecord,
            path: format!("{STACKING}/{name}"),
            content: Content::File(record),
        });
    }
    Ok((parsed.name, items))
}

/// A reader that hashes and counts what is read through it.
struct Hashing<R> {
    inner: R,
    hasher: Sha256,
    bytes: u64,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.hasher.update(&buffer[..read]);
        self.bytes += read as u64;
        Ok(read)
    }
}

/// A name beside `path` to write to before the file is renamed into place.
fn temporary_beside(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.writing", uuid::Uuid::new_v4().simple()));
    PathBuf::from(name)
}

/// Writes a workspace of `items` to `to`. The file is written under a
/// temporary name beside `to` and renamed over it, so a failed or stopped
/// export leaves no half-written workspace. Large files are copied in as
/// they are read, never held whole.
pub fn write(to: &Path, name: &str, items: &[Item], watch: &Watch) -> Result<Manifest> {
    for item in items {
        if !stays_inside(&item.path) || item.path == MANIFEST {
            bail!("{:?} cannot be an entry of a workspace", item.path);
        }
    }
    let temporary = temporary_beside(to);
    let written = write_to(&temporary, name, items, watch).and_then(|manifest| {
        std::fs::rename(&temporary, to).with_context(|| format!("writing {}", to.display()))?;
        Ok(manifest)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn write_to(temporary: &Path, name: &str, items: &[Item], watch: &Watch) -> Result<Manifest> {
    let size = |item: &Item| -> Result<u64> {
        Ok(match &item.content {
            Content::Bytes(bytes) => bytes.len() as u64,
            Content::File(path) => std::fs::metadata(path)
                .with_context(|| format!("reading {}", path.display()))?
                .len(),
        })
    };
    let sizes: Vec<u64> = items.iter().map(size).collect::<Result<_>>()?;
    let total: u64 = sizes.iter().sum();
    let file = std::fs::File::create(temporary)
        .with_context(|| format!("writing {}", temporary.display()))?;
    let mut archive = tar::Builder::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let mut entries = Vec::with_capacity(items.len());
    let mut done = 0_u64;
    for (item, bytes) in items.iter().zip(sizes) {
        if (watch.stopped)() {
            bail!("the export was stopped");
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        let before = done;
        let reader: Box<dyn Read> = match &item.content {
            Content::Bytes(bytes) => Box::new(std::io::Cursor::new(bytes.clone())),
            Content::File(path) => Box::new(
                std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?,
            ),
        };
        let mut reader = Watched {
            inner: Hashing {
                inner: reader.take(bytes),
                hasher: Sha256::new(),
                bytes: 0,
            },
            path: &item.path,
            before,
            total: Some(total),
            watch,
        };
        archive
            .append_data(&mut header, &item.path, &mut reader)
            .with_context(|| format!("adding {}", item.path))?;
        let hashing = reader.inner;
        // A file that shrank while it was read leaves an entry that is not
        // the file.
        if hashing.bytes != bytes {
            bail!("{} changed while it was read", item.path);
        }
        done += bytes;
        entries.push(Entry {
            path: item.path.clone(),
            kind: item.kind,
            bytes,
            sha256: hex(hashing.hasher.finalize()),
        });
    }
    // A workspace with no snapshots is one an older build reads.
    let version = if entries
        .iter()
        .any(|entry| entry.kind == EntryKind::Snapshots)
    {
        VERSION
    } else {
        VERSION_BEFORE_SNAPSHOTS
    };
    let manifest = Manifest {
        format: FORMAT.to_string(),
        version,
        name: name.to_string(),
        entries,
    };
    let text = serde_json::to_vec_pretty(&manifest)?;
    let mut header = tar::Header::new_gnu();
    header.set_size(text.len() as u64);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    archive
        .append_data(&mut header, MANIFEST, text.as_slice())
        .context("adding the manifest")?;
    let mut file = archive
        .into_inner()
        .context("finishing the workspace")?
        .into_inner()
        .map_err(|error| anyhow!("finishing the workspace: {}", error.error()))?;
    file.flush()?;
    file.sync_all()?;
    Ok(manifest)
}

/// A reader that reports how far a copy has got, and fails once the work
/// is stopped.
struct Watched<'a, R> {
    inner: Hashing<R>,
    path: &'a str,
    before: u64,
    total: Option<u64>,
    watch: &'a Watch<'a>,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if (self.watch.stopped)() {
            return Err(std::io::Error::other("the copy was stopped"));
        }
        let read = self.inner.read(buffer)?;
        (self.watch.progress)(self.path, self.before + self.inner.bytes, self.total);
        Ok(read)
    }
}

/// Writes the workspace of the picture whose document is at `document`
/// and whose store is at `store` to `to`.
pub fn export_picture(document: &Path, store: &Path, to: &Path, watch: &Watch) -> Result<Manifest> {
    let (name, items) = picture_items(document, store)?;
    write(to, &name, &items, watch)
}

/// Reads a workspace's manifest without copying anything out.
pub fn read_manifest(from: &Path) -> Result<Manifest> {
    let file = std::fs::File::open(from).with_context(|| format!("reading {}", from.display()))?;
    let mut archive = tar::Archive::new(file);
    for entry in archive
        .entries_with_seek()
        .with_context(|| not_a_workspace(from))?
    {
        let mut entry = entry.with_context(|| not_a_workspace(from))?;
        if entry.path_bytes().as_ref() == MANIFEST.as_bytes() {
            let mut text = Vec::new();
            entry
                .read_to_end(&mut text)
                .with_context(|| not_a_workspace(from))?;
            return parse_manifest(&text, from);
        }
    }
    bail!(
        "{} has no manifest: it is not a whole workspace",
        from.display()
    )
}

fn not_a_workspace(from: &Path) -> String {
    format!("{} is not a PSF Studio workspace", from.display())
}

fn parse_manifest(text: &[u8], from: &Path) -> Result<Manifest> {
    let manifest: Manifest = serde_json::from_slice(text).with_context(|| not_a_workspace(from))?;
    if manifest.format != FORMAT {
        bail!("{}", not_a_workspace(from));
    }
    if manifest.version > VERSION {
        bail!(
            "{} was written by a newer version (format {}; this build reads up to {VERSION})",
            from.display(),
            manifest.version
        );
    }
    Ok(manifest)
}

/// A picture a workspace was imported as.
#[derive(Clone, Debug)]
pub struct Imported {
    /// The picture's document.
    pub document: PathBuf,
    /// Where the picture's tile store goes. The import does not make it:
    /// the picture is prepared from its sources folder.
    pub store: PathBuf,
    pub manifest: Manifest,
}

/// A name for a picture's files: letters, digits, dashes and underscores.
fn file_name(text: &str) -> String {
    let name: String = text
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect();
    if name.trim_matches('-').is_empty() {
        "picture".to_string()
    } else {
        name
    }
}

/// Imports the workspace at `from` as a new picture in the folder
/// `pictures`: its document, history, snapshots, link, layer files and sources
/// folder. Nothing of a picture already there is written over.
///
/// Every entry is copied to a temporary folder in `pictures` first and
/// checked against the manifest: an entry the manifest does not list, one
/// whose size or SHA-256 differs, one whose path leaves the folder, and a
/// listed entry that is missing each refuse the whole import, and the
/// temporary folder is removed.
pub fn import_picture(from: &Path, pictures: &Path, watch: &Watch) -> Result<Imported> {
    std::fs::create_dir_all(pictures)
        .with_context(|| format!("creating {}", pictures.display()))?;
    let staging = pictures.join(format!(".import-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&staging).with_context(|| format!("creating {}", staging.display()))?;
    let imported =
        unpack(from, &staging, watch).and_then(|manifest| place(&staging, pictures, manifest));
    let _ = std::fs::remove_dir_all(&staging);
    imported
}

/// Copies every entry of the workspace into `staging` and checks each one
/// against the manifest.
fn unpack(from: &Path, staging: &Path, watch: &Watch) -> Result<Manifest> {
    let total = std::fs::metadata(from).ok().map(|metadata| metadata.len());
    let file = std::fs::File::open(from).with_context(|| format!("reading {}", from.display()))?;
    let mut archive = tar::Archive::new(std::io::BufReader::with_capacity(1 << 20, file));
    let mut found: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut manifest: Option<Manifest> = None;
    let mut done = 0_u64;
    for entry in archive.entries().with_context(|| not_a_workspace(from))? {
        if (watch.stopped)() {
            bail!("the import was stopped");
        }
        let entry = entry.with_context(|| not_a_workspace(from))?;
        let path = String::from_utf8(entry.path_bytes().into_owned())
            .map_err(|_| anyhow!("{} has an entry whose name is not text", from.display()))?;
        if !entry.header().entry_type().is_file() {
            bail!(
                "{} has an entry that is not a file ({path}): it is not a workspace Studio wrote",
                from.display()
            );
        }
        if path == MANIFEST {
            let mut text = Vec::new();
            let mut entry = entry;
            entry
                .read_to_end(&mut text)
                .with_context(|| not_a_workspace(from))?;
            manifest = Some(parse_manifest(&text, from)?);
            continue;
        }
        if !stays_inside(&path) {
            bail!(
                "{} has an entry whose path leaves the picture's folder ({path}); nothing was imported",
                from.display()
            );
        }
        if found.contains_key(&path) {
            bail!("{} has the entry {path} twice", from.display());
        }
        let to = staging.join(&path);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        let mut reader = Watched {
            inner: Hashing {
                inner: entry,
                hasher: Sha256::new(),
                bytes: 0,
            },
            path: &path,
            before: done,
            total,
            watch,
        };
        let mut out =
            std::fs::File::create(&to).with_context(|| format!("writing {}", to.display()))?;
        std::io::copy(&mut reader, &mut out).with_context(|| format!("copying {path}"))?;
        out.sync_all()?;
        let hashing = reader.inner;
        done += hashing.bytes;
        found.insert(path, (hashing.bytes, hex(hashing.hasher.finalize())));
    }
    let Some(manifest) = manifest else {
        bail!(
            "{} has no manifest: it is not a whole workspace",
            from.display()
        );
    };
    for entry in &manifest.entries {
        match found.remove(&entry.path) {
            None => bail!(
                "{} lists {} and does not hold it; nothing was imported",
                from.display(),
                entry.path
            ),
            Some((bytes, sha256)) if bytes != entry.bytes || sha256 != entry.sha256 => bail!(
                "{} in {} is not the file the manifest lists: it was changed or damaged; nothing was imported",
                entry.path,
                from.display()
            ),
            Some(_) => {}
        }
    }
    if let Some(extra) = found.keys().next() {
        bail!(
            "{} holds {extra}, which its manifest does not list; nothing was imported",
            from.display()
        );
    }
    Ok(manifest)
}

/// Moves a checked workspace's files from `staging` into `pictures` as a
/// new picture.
fn place(staging: &Path, pictures: &Path, manifest: Manifest) -> Result<Imported> {
    let has = |kind: EntryKind| manifest.entries.iter().any(|entry| entry.kind == kind);
    if !has(EntryKind::Document) || !staging.join(DOCUMENT).is_file() {
        bail!("the workspace holds no document");
    }
    if !staging.join(SOURCES).join(SOURCES_FILE).is_file() {
        bail!("the workspace does not list the picture's stacks");
    }
    let text = std::fs::read_to_string(staging.join(DOCUMENT)).context("reading the document")?;
    let mut document = Document::from_json(&text).context("reading the workspace's document")?;
    // The files the layers followed are on the computer the workspace came
    // from. Here, each layer shows the copy the workspace brought.
    document.stop_following_files();
    // A name no picture here has.
    let stem = file_name(&manifest.name);
    let free = |name: &str| {
        [
            "json",
            "pgtiles",
            "sources",
            "files",
            "history.gz",
            "snapshots.json",
            "server.json",
            STACKING,
        ]
        .iter()
        .all(|extension| !pictures.join(format!("{name}.{extension}")).exists())
    };
    let name = std::iter::once(stem.clone())
        .chain((2..1000).map(|number| format!("{stem}-{number}")))
        .find(|name| free(name))
        .unwrap_or_else(|| format!("{stem}-{}", uuid::Uuid::new_v4().simple()));
    let document_path = pictures.join(format!("{name}.json"));
    let store = pictures.join(format!("{name}.pgtiles"));
    let rename = |from: PathBuf, to: PathBuf| -> Result<()> {
        if from.exists() {
            std::fs::rename(&from, &to).with_context(|| format!("writing {}", to.display()))?;
        }
        Ok(())
    };
    rename(
        staging.join(SOURCES),
        crate::tools::host::sources_folder(&store),
    )?;
    rename(staging.join(FILES), layer_files_folder(&document_path))?;
    rename(staging.join(HISTORY), history_path(&document_path))?;
    rename(staging.join(SNAPSHOTS), snapshots_path(&document_path))?;
    rename(staging.join(SERVER_LINK), server_link_path(&document_path))?;
    rename(staging.join(STACKING), stacking_folder(&store))?;
    // The picture came from a workspace: its stacks are in its own folder,
    // as a server's are, and no server sent them.
    write_atomically(
        &crate::tools::host::sources_folder(&store).join(IMPORTED_FILE),
        serde_json::json!({ "workspace": manifest.name }).to_string(),
    )?;
    // The document last: a picture is listed once its document is there.
    write_atomically(&document_path, document.to_json())?;
    Ok(Imported {
        document: document_path,
        store,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{FileStamp, LayerFile, LayerRecord, LayerSource};

    /// A picture's files in `folder`: a document with one file layer, its
    /// history and link, and a sources folder that lists one stack read in
    /// place from elsewhere and holds a plate solve.
    fn picture(folder: &Path) -> (PathBuf, PathBuf) {
        let document_path = folder.join("Iris.json");
        let store = folder.join("Iris.pgtiles");
        let files = layer_files_folder(&document_path);
        std::fs::create_dir_all(&files).unwrap();
        let edit = folder.join("retouched.tif");
        std::fs::write(&edit, b"a retouched picture").unwrap();
        let stamp = FileStamp::of(&edit).unwrap();
        let file = LayerFile {
            name: "retouched.tif".to_string(),
            stamp,
            follows: Some(edit.clone()),
            origin: None,
        };
        std::fs::copy(&edit, files.join(file.stored_name())).unwrap();
        let mut document = Document::new("Iris nebula");
        document
            .insert_layer(
                usize::MAX,
                LayerRecord::new("Retouched", LayerSource::File { file }),
            )
            .unwrap();
        std::fs::write(&document_path, document.to_json()).unwrap();
        std::fs::write(history_path(&document_path), b"history").unwrap();
        std::fs::write(snapshots_path(&document_path), b"snapshots").unwrap();
        std::fs::write(server_link_path(&document_path), b"{\"server\":\"x\"}").unwrap();
        let sources = crate::tools::host::sources_folder(&store);
        std::fs::create_dir_all(&sources).unwrap();
        let stack = folder.join("elsewhere").join("Iris_L.fits");
        std::fs::create_dir_all(stack.parent().unwrap()).unwrap();
        std::fs::write(&stack, vec![7_u8; 5000]).unwrap();
        std::fs::write(
            sources.join(SOURCES_FILE),
            serde_json::json!([{
                "role": "luminance",
                "job_id": "abc123",
                "group_index": 0,
                "artifact_revision": "5000-1",
            }])
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            sources.join(PATHS_FILE),
            serde_json::json!({ "abc123": stack }).to_string(),
        )
        .unwrap();
        std::fs::write(sources.join("solve.json"), b"{}").unwrap();
        (document_path, store)
    }

    /// A stack read in place keeps its coverage and rejection maps beside
    /// it. A workspace brings them into the sources folder under the
    /// stack's name there, where an import finds them.
    #[test]
    fn a_workspace_brings_the_maps_kept_beside_a_stack_read_in_place() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        let maps = here.path().join("elsewhere").join("Iris_L-maps.json");
        std::fs::write(&maps, b"{\"version\":1}").unwrap();
        let workspace = here.path().join(format!("Field.{EXTENSION}"));
        let manifest = export_picture(&document, &store, &workspace, &Watch::none()).unwrap();
        let carried: Vec<&str> = manifest
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::SourceRecord)
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(
            carried,
            ["sources/abc123-0-maps.json", "sources/solve.json"]
        );

        let pictures = here.path().join("pictures");
        let imported = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        let sources = crate::tools::host::sources_folder(&imported.store);
        assert_eq!(
            std::fs::read(sources.join("abc123-0-maps.json")).unwrap(),
            b"{\"version\":1}"
        );
        let facts = crate::prepare::stack_facts(&sources);
        assert_eq!(
            facts[0].maps.as_deref(),
            Some(sources.join("abc123-0-maps.json").as_path())
        );
        // Exported again, the maps are carried once: they are among the
        // folder's records now.
        let second = pictures.join("again.psfstudio");
        let again =
            export_picture(&imported.document, &imported.store, &second, &Watch::none()).unwrap();
        assert_eq!(
            again
                .entries
                .iter()
                .filter(|entry| entry.path == "sources/abc123-0-maps.json")
                .count(),
            1
        );
    }

    /// Seiza chooses a frame's container by the file's extension, so an
    /// XISF stack keeps its extension in a workspace and after an import.
    #[test]
    fn an_xisf_stack_keeps_its_extension_through_a_workspace() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        let sources = crate::tools::host::sources_folder(&store);
        let stack = here.path().join("elsewhere").join("Iris_L.xisf");
        std::fs::write(&stack, vec![9_u8; 3000]).unwrap();
        std::fs::write(
            sources.join(PATHS_FILE),
            serde_json::json!({ "abc123": stack }).to_string(),
        )
        .unwrap();
        let workspace = here.path().join(format!("Iris.{EXTENSION}"));
        let manifest = export_picture(&document, &store, &workspace, &Watch::none()).unwrap();
        assert!(manifest
            .entries
            .iter()
            .any(|entry| entry.kind == EntryKind::Stack && entry.path == "sources/abc123-0.xisf"));

        let there = tempfile::tempdir().unwrap();
        let pictures = there.path().join("pictures");
        let imported = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        let sources = crate::tools::host::sources_folder(&imported.store);
        let stacks = stacks_of_sources(&sources).unwrap();
        assert_eq!(stacks[0].path, sources.join("abc123-0.xisf"));
        assert_eq!(std::fs::read(&stacks[0].path).unwrap(), vec![9_u8; 3000]);
    }

    /// A picture stacked from light frames brings the records of its
    /// stacking, and none of the frames, masters or stacks beside them.
    #[test]
    fn a_workspace_brings_the_record_of_a_pictures_stacking() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        let stacking = stacking_folder(&store);
        for folder in ["masters", "stacks", "work"] {
            std::fs::create_dir_all(stacking.join(folder)).unwrap();
        }
        std::fs::write(
            stacking.join("workspace.json"),
            b"{\"inputs\":[\"/frames\"]}",
        )
        .unwrap();
        std::fs::write(stacking.join("outcome.json"), b"{\"target\":\"Iris\"}").unwrap();
        std::fs::write(stacking.join("index.sqlite"), b"an index").unwrap();
        std::fs::write(stacking.join("masters/dark.fits"), vec![1_u8; 4000]).unwrap();
        std::fs::write(stacking.join("work/Iris_L.built.json"), b"{}").unwrap();

        let workspace = here.path().join(format!("Iris.{EXTENSION}"));
        let manifest = export_picture(&document, &store, &workspace, &Watch::none()).unwrap();
        let brought: Vec<&str> = manifest
            .entries
            .iter()
            .filter(|entry| entry.path.starts_with("stacking/"))
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(
            brought,
            ["stacking/outcome.json", "stacking/workspace.json"]
        );
        assert!(manifest
            .entries
            .iter()
            .filter(|entry| entry.path.starts_with("stacking/"))
            .all(|entry| entry.kind == EntryKind::StackingRecord));

        let there = tempfile::tempdir().unwrap();
        let pictures = there.path().join("pictures");
        let imported = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        let stacking = stacking_folder(&imported.store);
        assert_eq!(
            std::fs::read(stacking.join("workspace.json")).unwrap(),
            b"{\"inputs\":[\"/frames\"]}"
        );
        assert!(stacking.join("outcome.json").is_file());
        assert!(!stacking.join("index.sqlite").exists());
        assert!(!stacking.join("masters").exists());
    }

    #[test]
    fn a_workspace_brings_a_picture_to_another_folder() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        let workspace = here.path().join(format!("Iris.{EXTENSION}"));
        let manifest = export_picture(&document, &store, &workspace, &Watch::none()).unwrap();
        let kinds: Vec<EntryKind> = manifest.entries.iter().map(|entry| entry.kind).collect();
        assert_eq!(
            kinds,
            [
                EntryKind::Document,
                EntryKind::History,
                EntryKind::Snapshots,
                EntryKind::ServerLink,
                EntryKind::LayerFile,
                EntryKind::SourcesList,
                EntryKind::Stack,
                EntryKind::SourceRecord,
            ]
        );
        assert_eq!(read_manifest(&workspace).unwrap(), manifest);
        // A workspace that holds snapshots is of the version that has them.
        assert_eq!(manifest.version, VERSION);
        // No temporary file is left beside the workspace.
        let beside: Vec<_> = std::fs::read_dir(here.path())
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.contains(".writing"))
            .collect();
        assert!(beside.is_empty(), "{beside:?}");

        let there = tempfile::tempdir().unwrap();
        let pictures = there.path().join("pictures");
        let imported = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        assert_eq!(imported.document, pictures.join("Iris-nebula.json"));
        assert_eq!(imported.store, pictures.join("Iris-nebula.pgtiles"));
        let opened =
            Document::from_json(&std::fs::read_to_string(&imported.document).unwrap()).unwrap();
        assert_eq!(opened.name, "Iris nebula");
        // The layer shows the copy the workspace brought, and follows no
        // file of the computer it came from.
        let LayerSource::File { file } = &opened.layers().last().unwrap().source else {
            panic!("a file layer");
        };
        assert_eq!(file.follows, None);
        let copy = layer_files_folder(&imported.document).join(file.stored_name());
        assert_eq!(std::fs::read(copy).unwrap(), b"a retouched picture");
        assert_eq!(
            std::fs::read(history_path(&imported.document)).unwrap(),
            b"history"
        );
        assert_eq!(
            std::fs::read(snapshots_path(&imported.document)).unwrap(),
            b"snapshots"
        );
        assert!(server_link_path(&imported.document).is_file());
        // The stack is in the sources folder itself, with no list of paths.
        let sources = crate::tools::host::sources_folder(&imported.store);
        assert!(!sources.join(PATHS_FILE).exists());
        assert!(sources.join("solve.json").is_file());
        // The folder says the picture came from a workspace.
        let marker: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sources.join(IMPORTED_FILE)).unwrap()).unwrap();
        assert_eq!(marker["workspace"], "Iris nebula");
        // Exported again, the picture's workspace does not carry that note.
        let second = pictures.join("again.psfstudio");
        let again =
            export_picture(&imported.document, &imported.store, &second, &Watch::none()).unwrap();
        assert!(again
            .entries
            .iter()
            .all(|entry| !entry.path.ends_with(IMPORTED_FILE)));
        assert_eq!(again.entries.len(), manifest.entries.len());
        std::fs::remove_file(&second).unwrap();
        let stacks = stacks_of_sources(&sources).unwrap();
        assert_eq!(stacks[0].path, sources.join("abc123-0.fits"));
        assert_eq!(std::fs::read(&stacks[0].path).unwrap(), vec![7_u8; 5000]);
        // Nothing is left of the temporary folder.
        let left: Vec<_> = std::fs::read_dir(&pictures)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with(".import-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        // The same workspace again is another picture.
        let again = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        assert_eq!(again.document, pictures.join("Iris-nebula-2.json"));
    }

    /// A workspace of `entries` as given, with `manifest` as its last
    /// entry, written with no checks.
    fn raw_workspace(to: &Path, entries: &[(&[u8], &[u8])], manifest: &Manifest) {
        let mut archive = tar::Builder::new(std::fs::File::create(to).unwrap());
        let text = serde_json::to_vec(manifest).unwrap();
        for (path, content) in entries
            .iter()
            .copied()
            .chain([(MANIFEST.as_bytes(), text.as_slice())])
        {
            let mut header = tar::Header::new_gnu();
            // The name is written as given: `append_data` refuses `..`.
            header.as_old_mut().name[..path.len()].copy_from_slice(path);
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            archive.append(&header, content).unwrap();
        }
        archive.finish().unwrap();
    }

    fn entry(path: &str, kind: EntryKind, content: &[u8]) -> Entry {
        Entry {
            path: path.to_string(),
            kind,
            bytes: content.len() as u64,
            sha256: hex(Sha256::digest(content)),
        }
    }

    fn nothing_imported(pictures: &Path) {
        let left: Vec<_> = std::fs::read_dir(pictures)
            .map(|entries| entries.filter_map(Result::ok).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_changed_entry_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let workspace = folder.path().join("changed.psfstudio");
        let document = Document::new("Iris").to_json();
        let manifest = Manifest {
            format: FORMAT.to_string(),
            version: VERSION,
            name: "Iris".to_string(),
            entries: vec![
                entry(DOCUMENT, EntryKind::Document, document.as_bytes()),
                entry("sources/sources.json", EntryKind::SourcesList, b"[]"),
            ],
        };
        // The list of stacks is not the one the manifest hashed.
        raw_workspace(
            &workspace,
            &[
                (DOCUMENT.as_bytes(), document.as_bytes()),
                (b"sources/sources.json", b"[ ]"),
            ],
            &manifest,
        );
        let pictures = folder.path().join("pictures");
        let error = import_picture(&workspace, &pictures, &Watch::none()).unwrap_err();
        assert!(
            format!("{error:#}").contains("is not the file the manifest lists"),
            "{error:#}"
        );
        nothing_imported(&pictures);
    }

    #[test]
    fn an_entry_whose_path_leaves_the_folder_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let pictures = folder.path().join("pictures");
        for path in [
            "../outside.json",
            "/tmp/outside.json",
            "files/../../outside",
        ] {
            let workspace = folder.path().join("escape.psfstudio");
            let manifest = Manifest {
                format: FORMAT.to_string(),
                version: VERSION,
                name: "Iris".to_string(),
                entries: vec![entry(path, EntryKind::LayerFile, b"x")],
            };
            raw_workspace(&workspace, &[(path.as_bytes(), b"x")], &manifest);
            let error = import_picture(&workspace, &pictures, &Watch::none()).unwrap_err();
            assert!(
                format!("{error:#}").contains("leaves the picture's folder"),
                "{path}: {error:#}"
            );
            nothing_imported(&pictures);
            assert!(!folder.path().join("outside.json").exists());
        }
        assert!(stays_inside("files/abc.tif"));
        assert!(!stays_inside("files//abc.tif"));
        assert!(!stays_inside("C:\\abc.tif"));
        assert!(!stays_inside("./abc.tif"));
    }

    #[test]
    fn a_missing_entry_and_an_unlisted_one_are_reported() {
        let folder = tempfile::tempdir().unwrap();
        let pictures = folder.path().join("pictures");
        let document = Document::new("Iris").to_json();
        let listed = Manifest {
            format: FORMAT.to_string(),
            version: VERSION,
            name: "Iris".to_string(),
            entries: vec![
                entry(DOCUMENT, EntryKind::Document, document.as_bytes()),
                entry("sources/abc-0.fits", EntryKind::Stack, b"stack"),
            ],
        };
        let workspace = folder.path().join("missing.psfstudio");
        raw_workspace(
            &workspace,
            &[(DOCUMENT.as_bytes(), document.as_bytes())],
            &listed,
        );
        let error = import_picture(&workspace, &pictures, &Watch::none()).unwrap_err();
        assert!(
            format!("{error:#}").contains("lists sources/abc-0.fits and does not hold it"),
            "{error:#}"
        );
        nothing_imported(&pictures);
        // An entry the manifest does not list.
        let unlisted = Manifest {
            entries: vec![entry(DOCUMENT, EntryKind::Document, document.as_bytes())],
            ..listed
        };
        raw_workspace(
            &workspace,
            &[
                (DOCUMENT.as_bytes(), document.as_bytes()),
                (b"files/extra.tif", b"extra"),
            ],
            &unlisted,
        );
        let error = import_picture(&workspace, &pictures, &Watch::none()).unwrap_err();
        assert!(
            format!("{error:#}").contains("which its manifest does not list"),
            "{error:#}"
        );
        nothing_imported(&pictures);
        // A file that is no workspace, and one cut short before its manifest.
        let other = folder.path().join("other.psfstudio");
        std::fs::write(&other, b"not a workspace").unwrap();
        assert!(import_picture(&other, &pictures, &Watch::none()).is_err());
        nothing_imported(&pictures);
        // A workspace from a newer build.
        let newer = Manifest {
            version: VERSION + 1,
            ..unlisted
        };
        raw_workspace(
            &workspace,
            &[(DOCUMENT.as_bytes(), document.as_bytes())],
            &newer,
        );
        let error = import_picture(&workspace, &pictures, &Watch::none()).unwrap_err();
        assert!(format!("{error:#}").contains("newer version"), "{error:#}");
    }

    /// A picture with no snapshots is written as the version from before
    /// them, which an older build still reads; and an entry of a kind this
    /// build does not know leaves the manifest readable, so a workspace
    /// from a newer build is refused for its version.
    #[test]
    fn a_workspace_without_snapshots_is_one_an_older_build_reads() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        std::fs::remove_file(snapshots_path(&document)).unwrap();
        let workspace = here.path().join(format!("Iris.{EXTENSION}"));
        let manifest = export_picture(&document, &store, &workspace, &Watch::none()).unwrap();
        assert_eq!(manifest.version, VERSION_BEFORE_SNAPSHOTS);
        assert!(manifest
            .entries
            .iter()
            .all(|entry| entry.kind != EntryKind::Snapshots));
        let pictures = here.path().join("imported");
        let imported = import_picture(&workspace, &pictures, &Watch::none()).unwrap();
        assert!(!snapshots_path(&imported.document).exists());

        let newer = format!(
            r#"{{"format":"{FORMAT}","version":{},"name":"x","entries":[{{"path":"new.bin","kind":"a-kind-of-later","bytes":0,"sha256":""}}]}}"#,
            VERSION + 1
        );
        let error = parse_manifest(newer.as_bytes(), &workspace).unwrap_err();
        assert!(format!("{error:#}").contains("newer version"), "{error:#}");
    }

    #[test]
    fn a_stopped_export_leaves_no_file() {
        let here = tempfile::tempdir().unwrap();
        let (document, store) = picture(here.path());
        let workspace = here.path().join("stopped.psfstudio");
        let watch = Watch {
            progress: &|_, _, _| {},
            stopped: &|| true,
        };
        assert!(export_picture(&document, &store, &workspace, &watch).is_err());
        assert!(!workspace.exists());
        let beside: Vec<_> = std::fs::read_dir(here.path())
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.contains(".writing"))
            .collect();
        assert!(beside.is_empty(), "{beside:?}");
    }
}
