//! The start page: what Studio shows when no picture is open, and what
//! **Open** shows over the picture that is.
//!
//! The page lists the pictures Studio keeps, newest first, and has the two
//! ways to begin a picture: from stack files on this computer, or from a
//! PSF Guard server. A picture is a store (`NAME.pgtiles`) with its
//! document (`NAME.json`) beside it, in Studio's pictures folder.
//!
//! Studio also remembers the picture it has open, in `last-picture.json` in
//! its settings folder, and opens it again when it starts with nothing else
//! to open.

use super::page::Page;
use super::panes::{CONTROL, QUIET, SELECTED, WARNING};
use super::widgets::Panel;
use super::{Options, Studio};
use crate::studio_model::{Document, Row};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Role, SharedString};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

// Keep the full width of the stacking controls when there is room for
// recent pictures alongside them. Page adds 16 points on either side.
const ACTIONS_WIDTH: f32 = 688.0;
const RECENT_WIDTH: f32 = 420.0;
const COLUMN_GAP: f32 = 16.0;
const PAGE_PADDING: f32 = 32.0;

fn start_columns(width: f32, has_recent: bool) -> bool {
    has_recent && width >= ACTIONS_WIDTH + RECENT_WIDTH + COLUMN_GAP + PAGE_PADDING
}

/// How many pictures the page lists.
const MOST_RECENT: usize = 12;
/// How often the list is read again while the page shows.
const LIST_AGAIN: Duration = Duration::from_secs(2);

/// The picture Studio had open, as `last-picture.json` keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastPicture {
    pub store: PathBuf,
    pub document: PathBuf,
    /// The row selected in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<Row>,
}

impl LastPicture {
    /// Where Studio keeps it.
    pub fn path() -> PathBuf {
        super::servers::settings_folder().join("last-picture.json")
    }

    /// The picture `path` names; `None` when there is no file or it cannot
    /// be read.
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Writes the picture beside `path` and renames it over, so a crash
    /// never leaves half a file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let temporary = path.with_extension("json.saving");
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, path))
            .map_err(|error| error.to_string())
    }
}

/// What Studio opens as it starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Launch {
    /// The store the command line gave.
    Given,
    /// The generated example, for the benchmark and for `--example`.
    Example,
    /// The picture Studio had open when it last ran.
    Remembered(LastPicture),
    /// Nothing: the start page shows.
    StartPage,
}

/// What a launch opens. A store given on the command line comes first,
/// then the example when it was asked for. A link waiting to be opened
/// leaves the picture to the link. Otherwise the picture Studio had open
/// last, when its store and its document are both still there (`exists`
/// says whether a path is).
pub fn launch(
    options: &Options,
    link_waiting: bool,
    remembered: Option<LastPicture>,
    exists: &dyn Fn(&Path) -> bool,
) -> Launch {
    if options.open.is_some() {
        return Launch::Given;
    }
    if options.example || options.bench_output.is_some() {
        return Launch::Example;
    }
    if link_waiting {
        return Launch::StartPage;
    }
    match remembered {
        Some(last) if exists(&last.store) && exists(&last.document) => Launch::Remembered(last),
        _ => Launch::StartPage,
    }
}

/// Decides what this launch opens and sets `options` for it: a remembered
/// picture is opened as `--open` and `--document` would open it. Returns
/// the row to select in it, and whether the example is drawn.
pub fn prepare_launch(options: &mut Options) -> (Option<Row>, bool) {
    let decided = launch(
        options,
        super::open::links_waiting(),
        LastPicture::load(&LastPicture::path()),
        &|path| path.exists(),
    );
    match decided {
        Launch::Remembered(last) => {
            options.open = Some(last.store);
            options.document = Some(last.document);
            (last.selected, false)
        }
        Launch::Example => (None, true),
        Launch::Given | Launch::StartPage => (None, false),
    }
}

/// Whether `row` is one of `document`'s rows, so it can be selected again.
pub fn row_in(document: &Document, row: &Row) -> bool {
    let layers = document.layers();
    match row {
        Row::Final => true,
        // The layers combined have no row.
        Row::Combined => false,
        Row::Input(channel) | Row::InputStack(channel) => document.channels().contains(channel),
        Row::InputGroup { first, .. } => {
            crate::studio_model::nesting_group(document, first).is_some()
        }
        Row::InputStep { channel, step } => {
            document.channels().contains(channel) && document.step(*step).is_some()
        }
        Row::Layer(id) => layers.iter().any(|layer| layer.id == *id),
        Row::LayerStep { layer, step } => layers
            .iter()
            .any(|own| own.id == *layer && own.steps.iter().any(|own| own.id == *step)),
        Row::Mask(id) => document.masks().iter().any(|mask| mask.id == *id),
        Row::LayerMask(id) => crate::studio_model::LayerMask::of(document, *id).is_some(),
    }
}

/// Where a picture's inputs came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A PSF Guard server, at this address.
    Server(String),
    /// Stack files on this computer.
    Files,
    /// Light frames Studio stacked.
    LightFrames,
    /// A workspace file that was imported.
    Workspace,
    /// Not recorded beside the picture.
    Unknown,
}

/// One picture Studio keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct RecentPicture {
    pub store: PathBuf,
    pub document: PathBuf,
    /// The document's name, or the files' name for a picture never named.
    pub title: String,
    /// When the document was last written.
    pub changed: SystemTime,
    pub origin: Origin,
    // Distinguish copies without making every row show a long date.
    changed_label: Option<String>,
}

/// The pictures in `folder`, newest first by when each document was last
/// written, `most` at the most. A picture is a `NAME.json` document with a
/// `NAME.pgtiles` store beside it; any other file is passed over.
pub fn recent_pictures(folder: &Path, most: usize) -> Vec<RecentPicture> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, PathBuf, PathBuf)> = entries
        .filter_map(|entry| {
            let document = entry.ok()?.path();
            if document.extension()? != "json" {
                return None;
            }
            let store = document.with_extension("pgtiles");
            if !store.is_file() {
                return None;
            }
            let changed = std::fs::metadata(&document).ok()?.modified().ok()?;
            Some((changed, store, document))
        })
        .collect();
    // Newest first; pictures written at the same moment go by name, so the
    // list does not reorder itself.
    found.sort_by(|first, second| second.0.cmp(&first.0).then(first.2.cmp(&second.2)));
    let mut recent: Vec<_> = found
        .into_iter()
        .take(most)
        .map(|(changed, store, document)| RecentPicture {
            title: title_of(&document),
            origin: origin_of(&store, &document),
            store,
            document,
            changed,
            changed_label: None,
        })
        .collect();
    // The list is capped at twelve. Compare the displayed times too, since
    // copying a picture can preserve the original modification time.
    let times: Vec<_> = recent
        .iter()
        .map(|picture| {
            chrono::DateTime::<chrono::Local>::from(picture.changed)
                .format("%b %-d, %Y at %H:%M:%S")
                .to_string()
        })
        .collect();
    for i in 0..recent.len() {
        let mut copies = (0..recent.len())
            .filter(|&j| i != j && recent[i].title == recent[j].title)
            .peekable();
        if copies.peek().is_some() {
            let label = if copies.any(|j| times[i] == times[j]) {
                let file = recent[i]
                    .store
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                format!("{} · {file}", times[i])
            } else {
                times[i].clone()
            };
            recent[i].changed_label = Some(label);
        }
    }
    recent
}

/// A picture's title: its document's name when a person gave it one, else
/// the name of its files.
fn title_of(document: &Path) -> String {
    #[derive(Deserialize)]
    struct Named {
        #[serde(default)]
        name: String,
    }
    let named = std::fs::read_to_string(document)
        .ok()
        .and_then(|text| serde_json::from_str::<Named>(&text).ok())
        .map(|named| named.name)
        .unwrap_or_default();
    if named.trim().is_empty()
        || super::panes::SETUP_NAMES.contains(&named.as_str())
        || crate::studio_model::shown_name(&named) != named
    {
        document.file_stem().map_or_else(
            || "Untitled".to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        )
    } else {
        named
    }
}

/// Where a picture's inputs came from: the server its link names, a
/// workspace file when it was imported from one, or stack files when its
/// sources folder lists their paths.
fn origin_of(store: &Path, document: &Path) -> Origin {
    if let Some(link) = super::server_documents::ServerLink::load(document) {
        return Origin::Server(link.server);
    }
    if super::stacking::is_stacked_here(store) {
        return Origin::LightFrames;
    }
    let sources = store.with_extension("sources");
    if sources
        .join(psf_studio_core::workspace::IMPORTED_FILE)
        .is_file()
    {
        Origin::Workspace
    } else if sources.join(psf_studio_core::prepare::PATHS_FILE).is_file() {
        Origin::Files
    } else if sources.join("sources.json").is_file() {
        // Stacks a server sent are kept in the folder itself.
        Origin::Server(String::new())
    } else {
        Origin::Unknown
    }
}

/// The line under a picture's title: when it was last changed, and where
/// its inputs came from.
pub fn recent_line(picture: &RecentPicture, now: SystemTime) -> String {
    let seconds = |time: SystemTime| {
        time.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64)
    };
    let changed = format!(
        "Changed {}",
        picture
            .changed_label
            .clone()
            .unwrap_or_else(|| super::server_panel::ago(seconds(picture.changed), seconds(now)))
    );
    match &picture.origin {
        Origin::Server(address) if address.is_empty() => {
            format!("{changed} · from a PSF Guard server")
        }
        Origin::Server(address) => format!("{changed} · {address}"),
        Origin::Files => format!("{changed} · from stack files"),
        Origin::LightFrames => format!("{changed} · from light frames stacked in Studio"),
        Origin::Workspace => format!("{changed} · from a workspace file"),
        Origin::Unknown => changed,
    }
}

/// The start page's state.
#[derive(Default)]
pub struct Start {
    /// Whether a person opened the page over the picture.
    shown: bool,
    /// Whether the generated example is drawn in place of a picture.
    example: bool,
    recent: Vec<RecentPicture>,
    listed: Option<Instant>,
    /// What `last-picture.json` holds, as this program last wrote it.
    remembered: Option<LastPicture>,
    /// The store shown when the page was last looked at.
    seen: Option<PathBuf>,
    /// The catalogs a new picture needs that are not installed, as last
    /// looked for.
    missing_catalogs: Vec<&'static str>,
}

impl Start {
    pub fn new(example: bool) -> Self {
        Self {
            example,
            ..Self::default()
        }
    }
}

impl Studio {
    /// Whether a picture is open or opening: a store, or the example.
    pub(super) fn has_picture(&self) -> bool {
        self.start.example || self.store_path().is_some() || self.store_opening.is_some()
    }

    /// Whether the start page shows: with no picture open, or because a
    /// person opened it.
    pub(super) fn start_shown(&self) -> bool {
        self.start.shown || !self.has_picture()
    }

    /// Shows the start page over the picture, or the picture again.
    pub(super) fn show_start(&mut self, shown: bool) {
        self.start.shown = shown;
        self.open_menu = None;
        // Open and Back to the picture both leave Settings.
        self.show_settings(false);
        if shown {
            self.setup_open = false;
            self.list_recent();
        }
    }

    /// The pictures the page lists.
    pub(super) fn recent(&self) -> &[RecentPicture] {
        &self.start.recent
    }

    fn list_recent(&mut self) {
        self.start.recent = recent_pictures(&super::open::pictures_folder(), MOST_RECENT);
        self.start.listed = Some(Instant::now());
    }

    /// Keeps the page and `last-picture.json` in step with the picture
    /// open: called a few times a second.
    pub(super) fn follow_start(&mut self) {
        // A picture that opened while the page showed takes its place.
        let store = self.store_path().map(Path::to_path_buf);
        if store != self.start.seen {
            self.start.seen = store;
            if self.start.seen.is_some() {
                self.start.shown = false;
            }
        }
        if self.start_shown()
            && self
                .start
                .listed
                .is_none_or(|listed| listed.elapsed() >= LIST_AGAIN)
        {
            self.list_recent();
            // The page warns when the catalogs a new picture needs are
            // not installed.
            self.start.missing_catalogs = self.catalogs_missing();
        }
        // The picture open, and the row selected in it, are remembered for
        // the next launch. The example is not a picture.
        let (Some(store), Some(document)) = (
            self.store_path().map(Path::to_path_buf),
            self.document_path().map(Path::to_path_buf),
        ) else {
            return;
        };
        let last = LastPicture {
            store,
            document,
            selected: Some(self.selected.clone()),
        };
        if self.start.remembered.as_ref() != Some(&last) {
            // A file that cannot be written is tried again at the next
            // change; the picture is none the worse for it.
            let _ = last.save(&LastPicture::path());
            self.start.remembered = Some(last);
        }
    }

    /// Opens one of the pictures Studio keeps, by its store. The picture
    /// already open is shown again as it is.
    pub(super) fn open_recent(&mut self, store: &Path) -> Result<(), String> {
        if self.store_path() == Some(store) {
            self.show_start(false);
            return Ok(());
        }
        if self.is_running() {
            return Err(
                "Not opened: a run is under way. Stop it, or wait for it to end.".to_string(),
            );
        }
        let document = store.with_extension("json");
        if !store.is_file() || !document.is_file() {
            self.list_recent();
            return Err(format!(
                "Not opened: {} or its document is no longer there",
                store.display()
            ));
        }
        // The picture on screen keeps its last edits.
        self.save_document();
        self.show_picture(store.to_path_buf(), document);
        self.start.shown = false;
        Ok(())
    }

    /// The start page, over the tree, the canvas and the inspector.
    pub(super) fn start_page(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        // A stacking run started here shows its own page until its picture
        // opens.
        if let Some(page) = self.stacking_run_page(cx) {
            return page;
        }
        let now = SystemTime::now();
        let open_now = self.store_path().map(Path::to_path_buf);
        let rows: Vec<AnyElement> = self
            .recent()
            .iter()
            .enumerate()
            .map(|(index, picture)| {
                let store = picture.store.clone();
                let is_open = open_now.as_ref() == Some(&picture.store);
                let mut line = recent_line(picture, now);
                if is_open {
                    line.insert_str(0, "Open now · ");
                }
                div()
                    .id(("start-recent", index))
                    .role(Role::Button)
                    .aria_label(format!("{} · {line}", picture.title))
                    .tooltip(super::top_bar::tip(picture.title.clone(), line.clone()))
                    .px_3()
                    .py_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(rgb(if is_open { SELECTED } else { CONTROL }))
                    .hover(|row| row.border_color(rgb(SELECTED)))
                    .border_1()
                    .border_color(rgb(if is_open { SELECTED } else { CONTROL }))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(SharedString::from(picture.title.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(rgb(if is_open { 0xd8dee6 } else { QUIET }))
                            .child(SharedString::from(line)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.open_recent(&store) {
                            this.say(&error);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let has_picture = self.has_picture();
        let button = |label: &'static str, id: &'static str| {
            Self::button(label, id, false)
                .role(Role::Button)
                .aria_label(label)
        };
        let missing = &self.start.missing_catalogs;
        let columns = start_columns(width, !rows.is_empty());
        let extra = if columns {
            RECENT_WIDTH + COLUMN_GAP
        } else {
            0.0
        };
        let mut page =
            Page::new("start", "Open a picture").width(ACTIONS_WIDTH + PAGE_PADDING + extra);
        if has_picture {
            page = page.end(Self::action(Self::act(
                "Back to the picture",
                "start-back",
                false,
                cx,
                |this| this.show_start(false),
            )));
        }
        if !missing.is_empty() {
            page = page.child(
                Panel::of_cards()
                    .named(format!("Not installed: {}", missing.join(", ")))
                    .edge(WARNING)
                    .child(Self::note(
                        "Install these catalogs to plate solve new pictures and calibrate their colors.",
                    ))
                    .child(Self::action_line().child(
                        button("Install in Settings…", "start-install").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.show_settings(true);
                                cx.notify();
                            },
                        )),
                    )),
            );
        }
        let recent = Panel::of_cards()
            .named("Recent pictures")
            .children(rows.is_empty().then(|| Self::note("No pictures yet.")))
            .children(rows);
        let server = Panel::of_cards()
            .named("PSF Guard")
            .child(Self::note(
                "Open target stacks or a saved picture from a server.",
            ))
            .child(Self::action_line().child(
                button("Browse PSF Guard…", "start-server").on_click(cx.listener(
                    |this, _, window, cx| {
                        if !this.servers.open {
                            this.toggle_server_panel(window, cx);
                        }
                        cx.notify();
                    },
                )),
            ));
        let files = Panel::of_cards()
            .named("New picture from stack files")
            .children(self.stack_files_block(cx))
            .named("New picture from light frames")
            .children(self.stacking_block(cx))
            .named("Open a workspace file")
            .child(Self::note(
                "Import edits, history and stacks from a .psfstudio file.",
            ))
            .child(Self::action_line().child(
                button("Import workspace…", "start-workspace").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.pick_import_workspace(cx);
                        cx.notify();
                    },
                )),
            ))
            .named("Catalogs and models")
            .child(Self::note(
                "Install star catalogs for plate solving and color calibration, or models for noise reduction, sharpening and star removal.",
            ))
            .child(Self::action_line().child(
                button("Settings…", "start-settings").on_click(cx.listener(|this, _, _, cx| {
                    this.show_settings(true);
                    cx.notify();
                })),
            ));
        if columns {
            page.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(COLUMN_GAP))
                    .child(div().flex_1().min_w_0().child(recent))
                    .child(
                        div()
                            .flex_none()
                            .w(px(ACTIONS_WIDTH))
                            .child(server.with(files)),
                    ),
            )
        } else {
            // Keep the server chooser in sight even with a full recent list.
            page.with(server).with(recent).with(files)
        }
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_page_preserves_the_stacking_column_on_small_windows() {
        assert!(!start_columns(1024.0, true));
        assert!(start_columns(1280.0, true));
        assert!(!start_columns(1920.0, false));
    }

    fn touch(path: &Path, text: &str, seconds_ago: u64) {
        std::fs::write(path, text).unwrap();
        let when = SystemTime::now() - Duration::from_secs(seconds_ago);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn recent_pictures_are_listed_newest_first_with_their_titles() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        // A picture a person named, from stack files.
        touch(&at("iris-ab12.json"), r#"{"name": "Iris in LRGB"}"#, 3600);
        touch(&at("iris-ab12.pgtiles"), "", 3600);
        std::fs::create_dir(at("iris-ab12.sources")).unwrap();
        touch(&at("iris-ab12.sources/paths.json"), "{}", 3600);
        // A newer one never named, from a server.
        touch(&at("m42-p1-t2.json"), r#"{"name": "Default"}"#, 60);
        touch(&at("m42-p1-t2.pgtiles"), "", 60);
        touch(
            &at("m42-p1-t2.server.json"),
            r#"{"server": "http://guard:3000", "database": "a", "project": 1, "target": 2}"#,
            60,
        );
        // Files that are not pictures: a document with no store, a store's
        // side files, and a store with no document.
        touch(&at("gone.json"), "{}", 10);
        touch(&at("iris-ab12.prepared.json"), "{}", 10);
        touch(&at("iris-ab12.tools.json"), "{}", 10);
        touch(&at("lone.pgtiles"), "", 10);

        let listed = recent_pictures(folder.path(), 12);
        let titles: Vec<&str> = listed
            .iter()
            .map(|picture| picture.title.as_str())
            .collect();
        assert_eq!(titles, ["m42-p1-t2", "Iris in LRGB"]);
        assert_eq!(listed[0].origin, Origin::Server("http://guard:3000".into()));
        assert_eq!(listed[0].store, at("m42-p1-t2.pgtiles"));
        assert_eq!(listed[1].origin, Origin::Files);
        let line = recent_line(&listed[1], SystemTime::now());
        assert_eq!(line, "Changed 1 hour ago · from stack files");
        assert!(recent_line(&listed[0], SystemTime::now()).ends_with(" · http://guard:3000"));
        // No more than asked for, and none from a folder that is not there.
        assert_eq!(recent_pictures(folder.path(), 1).len(), 1);
        assert!(recent_pictures(&at("nowhere"), 12).is_empty());
    }

    #[test]
    fn matching_titles_show_local_times_and_identical_times_show_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (stem, seconds) in [("first", 300), ("second", 330), ("copy", 330)] {
            let path = folder.path().join(stem);
            touch(&path.with_extension("pgtiles"), "", 0);
            let document = path.with_extension("json");
            touch(&document, r#"{"name":"Iris"}"#, 0);
            std::fs::File::options()
                .write(true)
                .open(document)
                .unwrap()
                .set_modified(now - Duration::from_secs(seconds))
                .unwrap();
        }
        let listed = recent_pictures(folder.path(), 12);
        let first = recent_line(&listed[0], now);
        assert!(first.contains(" at "));
        assert!(!first.contains("first"));
        assert!(recent_line(&listed[1], now).ends_with(" · copy"));
        assert!(recent_line(&listed[2], now).ends_with(" · second"));
        assert!(recent_line(&recent_pictures(folder.path(), 1)[0], now).contains("ago"));
    }

    #[test]
    fn the_last_picture_is_written_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("last-picture.json");
        assert_eq!(LastPicture::load(&path), None);
        let last = LastPicture {
            store: "/pictures/iris.pgtiles".into(),
            document: "/pictures/iris.json".into(),
            selected: Some(Row::Final),
        };
        last.save(&path).unwrap();
        assert_eq!(LastPicture::load(&path), Some(last.clone()));
        // Written over, with no temporary file left.
        let other = LastPicture {
            selected: None,
            ..last
        };
        other.save(&path).unwrap();
        assert_eq!(LastPicture::load(&path), Some(other));
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        // A file that is not one reads as none.
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(LastPicture::load(&path), None);
    }

    #[test]
    fn a_launch_opens_what_was_given_then_the_last_picture() {
        let last = LastPicture {
            store: "/pictures/iris.pgtiles".into(),
            document: "/pictures/iris.json".into(),
            selected: None,
        };
        let there = |_: &Path| true;
        let plain = Options::default();
        // A plain launch opens the last picture, while it is still there.
        assert_eq!(
            launch(&plain, false, Some(last.clone()), &there),
            Launch::Remembered(last.clone())
        );
        let store_gone = |path: &Path| path != Path::new("/pictures/iris.pgtiles");
        assert_eq!(
            launch(&plain, false, Some(last.clone()), &store_gone),
            Launch::StartPage
        );
        assert_eq!(launch(&plain, false, None, &there), Launch::StartPage);
        // A link opens its own target.
        assert_eq!(
            launch(&plain, true, Some(last.clone()), &there),
            Launch::StartPage
        );
        // A store on the command line, the example and the benchmark come
        // before the last picture.
        let given = Options {
            open: Some("/other.pgtiles".into()),
            ..Options::default()
        };
        assert_eq!(
            launch(&given, true, Some(last.clone()), &there),
            Launch::Given
        );
        let example = Options {
            example: true,
            ..Options::default()
        };
        assert_eq!(
            launch(&example, false, Some(last.clone()), &there),
            Launch::Example
        );
        let bench = Options {
            bench_output: Some("/bench.json".into()),
            ..Options::default()
        };
        assert_eq!(launch(&bench, false, Some(last), &there), Launch::Example);
    }

    #[test]
    fn a_remembered_row_is_selected_only_while_the_document_has_it() {
        let document = super::super::panes::flow_document(&["red".to_string()]);
        // The layers combined have no row.
        assert!(!row_in(&document, &Row::Combined));
        assert!(row_in(&document, &Row::Final));
        assert!(row_in(&document, &Row::Input("red".into())));
        assert!(!row_in(&document, &Row::Input("ha".into())));
        let layer = document.layers()[0].id;
        assert!(row_in(&document, &Row::Layer(layer)));
        assert!(!row_in(&document, &Row::Layer(uuid::Uuid::new_v4())));
        assert!(!row_in(
            &document,
            &Row::LayerStep {
                layer,
                step: uuid::Uuid::new_v4()
            }
        ));
        // A document with no inputs has its one fixed row.
        let empty = super::super::panes::flow_document(&[]);
        assert!(row_in(&empty, &Row::Final));
        assert!(!row_in(&empty, &Row::Input("red".into())));
    }
}
