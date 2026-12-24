//! The start page's builder for a picture from stack files.
//!
//! A person adds stack files and sees, for each one, what Studio read from
//! it: the channel its FILTER header or its name gives, or that it is a
//! one-shot-color stack. Each row has the choices the file does not settle:
//! the channel, how a one-shot-color stack is split, and whether the file
//! holds a stack or the stars of one. **Open picture** prepares the picture
//! from the list as it stands.

use super::fuse_files::{several_telescopes, Optics};
use super::open::Holds;
use super::page::{unavailable, ListRow, SettingRow};
use super::widgets::Panel;
use super::Studio;
use gpui::{div, prelude::*, AnyElement, Context, PathPromptOptions, SharedString};
use psf_stacking::fuse::Cover;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::osc::OscMode;
use psf_studio_core::prepare::{channel_of_file, default_split_of_file, FileMarks};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The channels a stack file can be, in the order their buttons are drawn.
pub(super) const ROLES: [StackColorRole; 7] = [
    StackColorRole::Luminance,
    StackColorRole::Red,
    StackColorRole::Green,
    StackColorRole::Blue,
    StackColorRole::Ha,
    StackColorRole::Oiii,
    StackColorRole::Sii,
];

/// The channel `name` is in a saved picture: `luminance`, `red`, `green`,
/// `blue`, `ha`, `oiii` or `sii`.
pub(super) fn role_named(name: &str) -> Option<StackColorRole> {
    serde_json::from_value(serde_json::Value::String(name.trim().to_lowercase())).ok()
}

/// What Studio read from a stack file when it was added.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Read {
    /// One channel's stack, with the channel its FILTER header or its name
    /// gives. `None` when neither gives one.
    Channel(Option<StackColorRole>),
    /// A one-shot-color stack, with the split its filter suggests.
    OneShotColor(OscMode),
    /// A file that could not be read, with the reason.
    Unreadable(String),
}

/// A stack file on the builder's list, with what a person chose for it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChosenStack {
    pub path: PathBuf,
    pub read: Read,
    pub optics: Optics,
    /// The channel a person chose for one channel's stack.
    pub role: Option<StackColorRole>,
    /// The split a person chose for a one-shot-color stack.
    pub mode: Option<OscMode>,
    /// What the file holds for its channel.
    pub holds: Holds,
    /// Whether the file itself shows what it holds, by its name or its
    /// headers ([`Holds::shown_by`]): a person's choice does not change
    /// that.
    pub shown: bool,
    /// Whether the file is already one of the open picture's files, on
    /// Setup's list: its channel and its split stay as they are, and it
    /// stays on the list.
    pub kept: bool,
}

impl ChosenStack {
    /// Reads what the file at `path` is from its header and its name.
    pub(super) fn read(path: PathBuf) -> Self {
        let read = match psf_studio_core::osc::planes(&path) {
            Ok(3) => match default_split_of_file(&path) {
                Ok((split, _)) => Read::OneShotColor(split.mode),
                Err(error) => Read::Unreadable(format!("{error:#}")),
            },
            Ok(_) => Read::Channel(channel_of_file(&path).ok()),
            Err(error) => Read::Unreadable(format!("{error:#}")),
        };
        let shown = Holds::shown_by(&path);
        Self {
            holds: shown.unwrap_or(Holds::Stack),
            shown: shown.is_some(),
            kept: false,
            optics: Optics::of(&path),
            path,
            read,
            role: None,
            mode: None,
        }
    }

    /// The file's name, for a person to read.
    pub(super) fn name(&self) -> String {
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// The channels the file gives the picture: the chosen channel or the
    /// one read from the file, or the channels of a one-shot-color stack's
    /// split. Empty while a channel is still to be chosen.
    pub(super) fn roles(&self) -> Vec<StackColorRole> {
        match &self.read {
            Read::Channel(read) => self.role.or(*read).into_iter().collect(),
            Read::OneShotColor(suggested) => self.mode.unwrap_or(*suggested).roles().to_vec(),
            Read::Unreadable(_) => Vec::new(),
        }
    }
}

/// The start page's list of stack files for a new picture.
#[derive(Default)]
pub struct StackFiles {
    files: Vec<ChosenStack>,
    /// The part of the sky the picture covers when a channel has several
    /// stacks.
    cover: Cover,
}

/// One of the two lists of stack files a person edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Listed {
    /// The start page's list, for a new picture.
    NewPicture,
    /// Setup's list of the open picture's files.
    OpenPicture,
}

/// Setup's list of the open picture's stack files: the files the picture
/// was prepared from, as its sources folder lists them, and the files and
/// choices a person added since. **Prepare the picture again** applies
/// them.
#[derive(Default)]
pub struct PictureFiles {
    /// The store of the picture the list was read for.
    store: Option<PathBuf>,
    /// When the picture's list of sources was written, as the list was
    /// read. A run that prepares the picture writes it again.
    read_at: Option<std::time::SystemTime>,
    files: Vec<ChosenStack>,
    /// The part of the sky the picture covers when a channel has several
    /// stacks.
    cover: Cover,
    /// Whether a person changed the list since it was read.
    edited: bool,
    /// Whether a run was started to prepare the picture from the list.
    /// The list is read again when that run writes the picture's sources.
    applying: bool,
    /// How many times the list was read or changed, for redrawing.
    changes: usize,
}

impl PictureFiles {
    /// A number that differs when the list was read again or changed.
    pub(super) fn mark(&self) -> usize {
        self.changes
    }
}

/// The open picture's stack files as its sources folder lists them, each
/// with its channel, its split and what it holds. Empty for a picture from
/// a server. `stacked` is the folder of the stacks Studio made from the
/// picture's light frames.
pub(super) fn saved_picture_files(folder: &Path, stacked: &Path) -> Vec<ChosenStack> {
    use psf_studio_core::prepare::{osc_origins, picture_files, picture_marks, picture_roles};
    let Some(files) = picture_files(folder) else {
        return Vec::new();
    };
    let marks = picture_marks(folder);
    let roles = picture_roles(folder);
    let modes: BTreeMap<PathBuf, OscMode> = osc_origins(folder)
        .into_iter()
        .map(|origin| (origin.file, origin.split.mode))
        .collect();
    files
        .into_iter()
        .map(|path| {
            let mut file = ChosenStack::read(path);
            file.kept = true;
            file.role = roles.get(&file.path).copied();
            file.mode = modes.get(&file.path).copied();
            file.holds = Holds::of(&file.path, &marks);
            // Stars and a comet stack the picture already has stay what
            // they are, and so does a stack Studio made from light frames.
            file.shown = file.shown || file.holds != Holds::Stack || file.path.starts_with(stacked);
            file
        })
        .collect()
}

/// A one-shot-color split, in a few words for a button.
fn mode_words(mode: OscMode) -> &'static str {
    match mode {
        OscMode::Rgb => "Red, green, blue",
        OscMode::HaOiii => "H-alpha and OIII",
        OscMode::SiiOiii => "SII and OIII",
    }
}

/// Why the picture cannot be opened from `files` as they stand, a sentence
/// for each reason. Empty when it can.
pub(super) fn problems(files: &[ChosenStack]) -> Vec<String> {
    let mut problems = Vec::new();
    for file in files {
        match &file.read {
            // A file the open picture has cannot be taken off its list.
            Read::Unreadable(why) if file.kept => problems.push(format!(
                "{} could not be read ({why}). Put the file back at {}.",
                file.name(),
                file.path.display()
            )),
            Read::Unreadable(why) => problems.push(format!(
                "{} could not be read ({why}). Remove it from the list.",
                file.name()
            )),
            Read::Channel(None) if file.role.is_none() => problems.push(format!(
                "Choose the channel of {}: neither its FILTER header nor its name gives one.",
                file.name()
            )),
            _ => {}
        }
    }
    let of = |holds: Holds| {
        files
            .iter()
            .filter(move |file| file.holds == holds)
            .flat_map(|file| file.roles().into_iter().map(move |role| (role, file)))
            .collect::<Vec<_>>()
    };
    // A channel takes one file of stars and one comet stack. Several
    // stacks of a channel are fused ([`fusing`]).
    for holds in [Holds::Stars, Holds::Comet] {
        let listed = of(holds);
        for (at, (role, file)) in listed.iter().enumerate() {
            if let Some((_, first)) = listed[..at].iter().find(|(other, _)| other == role) {
                let (first, file, role) = (first.name(), file.name(), role.label());
                problems.push(match holds {
                    Holds::Stars => format!(
                        "{first} and {file} are both the stars of {role}. A stack takes one file of stars: remove one, or change its channel."
                    ),
                    _ => format!(
                        "{first} and {file} are both {role} stacks made on the comet. A picture takes one for each channel: remove one, or change its channel."
                    ),
                });
            }
        }
    }
    let stacks = of(Holds::Stack);
    for (role, file) in of(Holds::Stars) {
        if !stacks.iter().any(|(stack, _)| *stack == role) {
            problems.push(format!(
                "{} holds the stars of {}, and no {} stack is on the list. Add the stack the stars were taken from.",
                file.name(),
                role.label(),
                role.label()
            ));
        }
    }
    for (role, file) in of(Holds::Comet) {
        if !stacks.iter().any(|(stack, _)| *stack == role) {
            problems.push(format!(
                "{} is a {} stack made on the comet, and no {} stack made on the stars is on the list. Add the stack of the same frames made on the stars: Studio places the comet stack by it.",
                file.name(),
                role.label(),
                role.label()
            ));
        }
    }
    // Stars and a comet stack belong to one stack's pixels, and a fused
    // stack is not any one file's.
    for holds in [Holds::Stars, Holds::Comet] {
        for (role, file) in of(holds) {
            if stacks.iter().filter(|(stack, _)| *stack == role).count() > 1 {
                let role = role.label();
                problems.push(format!(
                    "{} {}, and the list has several {role} stacks, which Studio fuses into one. Leave one {role} stack on the list.",
                    file.name(),
                    match holds {
                        Holds::Stars => format!("holds the stars of {role}"),
                        _ => format!("is a {role} stack made on the comet"),
                    }
                ));
            }
        }
    }
    if !files.is_empty() && stacks.is_empty() && problems.is_empty() {
        problems.push(
            "Add at least one stack: every file on the list holds stars or a comet stack."
                .to_string(),
        );
    }
    problems
}

/// The channels with more than one stack on the list, each with the names
/// of its files.
fn fused_channels(files: &[ChosenStack]) -> Vec<(StackColorRole, Vec<String>)> {
    let mut of_role: Vec<(StackColorRole, Vec<String>)> = Vec::new();
    for file in files.iter().filter(|file| file.holds == Holds::Stack) {
        for role in file.roles() {
            match of_role.iter_mut().find(|(listed, _)| *listed == role) {
                Some((_, names)) => names.push(file.name()),
                None => of_role.push((role, vec![file.name()])),
            }
        }
    }
    of_role.retain(|(_, names)| names.len() > 1);
    of_role
}

/// Whether Studio places the stacks on the list on one canvas: a channel
/// has several, or they may be from several telescopes.
fn share_a_canvas(files: &[ChosenStack]) -> bool {
    !fused_channels(files).is_empty()
        || several_telescopes(
            &files
                .iter()
                .filter(|file| file.holds == Holds::Stack)
                .map(|file| file.optics.clone())
                .collect::<Vec<_>>(),
        )
}

/// What Studio does with the channels that have more than one stack on the
/// list, a sentence for each: their stacks are fused into one. `catalog`
/// says whether the star catalog, which fusing plate solves with, is on
/// this computer; it is asked only when Studio needs it. Stacks from
/// different telescopes, one for each channel, are placed on the same
/// pixels, which needs it too.
pub(super) fn fusing(files: &[ChosenStack], catalog: impl FnOnce() -> bool) -> Vec<String> {
    let of_role = fused_channels(files);
    if !share_a_canvas(files) {
        return Vec::new();
    }
    let installed = catalog();
    if of_role.is_empty() {
        return vec![if installed {
            "The stacks are from different telescopes or cameras. Studio plate solves them and places them on the same pixels."
        } else {
            "The stacks are from different telescopes or cameras. Lining them up may need the star catalog, which is not installed. Install it in Settings."
        }
        .to_string()];
    }
    of_role
        .into_iter()
        .map(|(role, names)| {
            let role = role.label();
            let (last, rest) = names.split_last().expect("several stacks");
            let listed = format!(
                "{} and {last} are {} {role} stacks",
                rest.join(", "),
                if names.len() == 2 { "both" } else { "all" }
            );
            if installed {
                format!(
                    "{listed}. Studio fuses them into one stack: each counts by how sharp and how clean it is."
                )
            } else {
                format!(
                    "{listed}. Fusing them needs the star catalog, which is not installed. Install it in Settings, or leave one {role} stack on the list."
                )
            }
        })
        .collect()
}

/// The picture's channels as the list stands, in the order of [`ROLES`].
pub(super) fn channels_line(files: &[ChosenStack]) -> String {
    let given: Vec<StackColorRole> = files
        .iter()
        .filter(|file| file.holds == Holds::Stack)
        .flat_map(ChosenStack::roles)
        .collect();
    ROLES
        .iter()
        .filter(|role| given.contains(role))
        .map(|role| role.label())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What [`Studio::open_files_as`] is given for `files`: the files, the
/// splits a person chose, the files that hold stars or a comet stack, and
/// the channels a person chose.
pub(super) type Choices = (
    Vec<PathBuf>,
    BTreeMap<PathBuf, OscMode>,
    FileMarks,
    BTreeMap<PathBuf, StackColorRole>,
);

pub(super) fn choices(files: &[ChosenStack]) -> Choices {
    let mut modes = BTreeMap::new();
    let mut roles = BTreeMap::new();
    for file in files {
        if let (Read::OneShotColor(_), Some(mode)) = (&file.read, file.mode) {
            modes.insert(file.path.clone(), mode);
        }
        if let (Read::Channel(_), Some(role)) = (&file.read, file.role) {
            roles.insert(file.path.clone(), role);
        }
    }
    (
        files.iter().map(|file| file.path.clone()).collect(),
        modes,
        marks_of(files.iter().map(|file| (&file.path, file.holds))),
        roles,
    )
}

/// The marks that list each file by what it holds.
pub(super) fn marks_of<'a>(files: impl Iterator<Item = (&'a PathBuf, Holds)>) -> FileMarks {
    let mut marks = FileMarks::default();
    for (file, holds) in files {
        match holds {
            Holds::Stack => {}
            Holds::Stars => marks.stars.push(file.clone()),
            Holds::Comet => marks.comets.push(file.clone()),
        }
    }
    marks
}

impl Studio {
    /// Adds `files` to the start page's list of stack files, each read for
    /// what it is. A file already on the list stays as it is.
    pub(super) fn add_stack_files(&mut self, files: Vec<PathBuf>) {
        for file in files {
            if !self.new_picture.files.iter().any(|kept| kept.path == file) {
                self.new_picture.files.push(ChosenStack::read(file));
            }
        }
    }

    /// Changes the stack file `path` on the start page's list. Returns
    /// whether the file is on the list.
    pub(super) fn set_stack_file(
        &mut self,
        path: &Path,
        change: impl FnOnce(&mut ChosenStack),
    ) -> bool {
        self.set_listed_file(Listed::NewPicture, path, change)
    }

    fn listed_files(&mut self, list: Listed) -> &mut Vec<ChosenStack> {
        match list {
            Listed::NewPicture => &mut self.new_picture.files,
            Listed::OpenPicture => &mut self.picture_files.files,
        }
    }

    /// Changes the stack file `path` on `list`. Returns whether the file
    /// is on the list.
    pub(super) fn set_listed_file(
        &mut self,
        list: Listed,
        path: &Path,
        change: impl FnOnce(&mut ChosenStack),
    ) -> bool {
        let found = match self
            .listed_files(list)
            .iter_mut()
            .find(|file| file.path == path)
        {
            Some(file) => {
                change(file);
                true
            }
            None => false,
        };
        if found && list == Listed::OpenPicture {
            self.picture_files.edited = true;
            self.picture_files.changes += 1;
        }
        found
    }

    /// Chooses the part of the sky the picture of `list` covers.
    pub(super) fn set_cover(&mut self, list: Listed, cover: Cover) {
        match list {
            Listed::NewPicture => self.new_picture.cover = cover,
            Listed::OpenPicture if self.picture_files.cover != cover => {
                self.picture_files.cover = cover;
                self.picture_files.edited = true;
                self.picture_files.changes += 1;
            }
            Listed::OpenPicture => {}
        }
    }

    /// The choice of the part of the sky a picture covers. `None` for a
    /// list whose picture has the frame of its first stack.
    fn cover_row(&self, list: Listed, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (files, chosen, id) = match list {
            Listed::NewPicture => (
                &self.new_picture.files,
                self.new_picture.cover,
                "start-files-cover",
            ),
            Listed::OpenPicture => (
                &self.picture_files.files,
                self.picture_files.cover,
                "setup-files-cover",
            ),
        };
        if !share_a_canvas(files) {
            return None;
        }
        let buttons = Cover::ALL.into_iter().enumerate().map(|(at, cover)| {
            Self::act(cover.label(), (id, at), chosen == cover, cx, move |this| {
                this.set_cover(list, cover)
            })
        });
        let moves = match list {
            Listed::OpenPicture => {
                " Changing this moves the picture's crop and masks off their places."
            }
            Listed::NewPicture => "",
        };
        Some(
            SettingRow::new("Sky in the picture", Self::choice_flow().children(buttons))
                .note(SharedString::from(format!("{}{moves}", chosen.help())))
                .into_any_element(),
        )
    }

    /// Takes the stack file `path` off `list`, or every file a person can
    /// take off with `None`. A file the open picture already has stays.
    pub(super) fn remove_listed_files(&mut self, list: Listed, path: Option<&Path>) {
        self.listed_files(list)
            .retain(|file| file.kept || path.is_some_and(|path| file.path != path));
        if list == Listed::OpenPicture {
            self.picture_files.edited = true;
            self.picture_files.changes += 1;
        }
    }

    /// Takes the stack file `path` off the start page's list, or every
    /// file with `None`.
    pub(super) fn remove_stack_files(&mut self, path: Option<&Path>) {
        self.remove_listed_files(Listed::NewPicture, path);
    }

    /// Opens the stack files on the list as a picture. Returns whether the
    /// run that prepares it started; the status line gives the reason when
    /// it did not.
    pub(super) fn open_chosen_stacks(&mut self) -> bool {
        if let Some(problem) = problems(&self.new_picture.files).into_iter().next() {
            self.say(&format!("Not opened: {problem}"));
            return false;
        }
        let (files, modes, marks, roles) = choices(&self.new_picture.files);
        if files.is_empty() {
            self.say("Not opened: add the stack files first");
            return false;
        }
        self.open_files_as(files, &modes, &marks, &roles, self.new_picture.cover)
    }

    /// Reads Setup's list of the open picture's stack files again when
    /// another picture is open, or when a run wrote the picture's sources
    /// again. A list a person is changing stays as it is.
    pub(super) fn follow_picture_files(&mut self) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            if self.picture_files.store.is_some() {
                self.picture_files = PictureFiles {
                    changes: self.picture_files.changes + 1,
                    ..PictureFiles::default()
                };
            }
            return;
        };
        let folder = psf_studio_core::tools::host::sources_folder(&store);
        let written = std::fs::metadata(folder.join(psf_studio_core::prepare::SOURCES_FILE))
            .and_then(|file| file.modified())
            .ok();
        // A run that ended without preparing the picture leaves the list
        // with its changes, to be tried again or discarded.
        if self.picture_files.applying && !self.is_running() && self.store_opening.is_none() {
            self.picture_files.applying = self.picture_files.read_at != written;
        }
        let list = &self.picture_files;
        if list.store.as_deref() == Some(store.as_path())
            && (list.read_at == written || (list.edited && !list.applying))
        {
            return;
        }
        let stacked = psf_studio_core::workspace::stacking_folder(&store).join("stacks");
        self.picture_files = PictureFiles {
            files: saved_picture_files(&folder, &stacked),
            cover: super::fuse_files::picture_cover(&folder).unwrap_or_default(),
            store: Some(store),
            read_at: written,
            edited: false,
            applying: false,
            changes: self.picture_files.changes + 1,
        };
    }

    /// Adds `files` to Setup's list of the open picture's stack files,
    /// each read for what it is. Nothing is prepared until a person asks.
    pub(super) fn add_picture_files(&mut self, files: Vec<PathBuf>) {
        self.follow_picture_files();
        // Stars and a comet stack of three channels are split as the
        // picture's one-shot-color stack is.
        let split = self
            .picture_files
            .files
            .iter()
            .find(|file| matches!(file.read, Read::OneShotColor(_)))
            .and_then(|file| file.mode);
        for file in files {
            if self
                .picture_files
                .files
                .iter()
                .any(|kept| kept.path == file)
            {
                continue;
            }
            let mut file = ChosenStack::read(file);
            if matches!(file.read, Read::OneShotColor(_)) {
                file.mode = split.or(file.mode);
            }
            self.picture_files.files.push(file);
        }
        self.picture_files.edited = true;
        self.picture_files.changes += 1;
    }

    /// Forgets the changes a person made to Setup's list of stack files:
    /// the list is read from the picture again.
    pub(super) fn discard_picture_file_changes(&mut self) {
        self.picture_files = PictureFiles {
            changes: self.picture_files.changes + 1,
            ..PictureFiles::default()
        };
        self.follow_picture_files();
    }

    /// Prepares the open picture again from Setup's list of stack files:
    /// with the files a person added and with what each file holds. The
    /// picture keeps its layers and steps, and a new channel's stack
    /// becomes a new input. Returns whether the run started; the status
    /// line gives the reason when it did not.
    pub(super) fn apply_picture_files(&mut self) -> bool {
        use psf_studio_core::prepare::{picture_files, picture_marks};
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            self.say("Not prepared: no picture is open");
            return false;
        };
        if self.picture_files.store.as_deref() != Some(store.as_path()) {
            self.say("Not prepared: open Picture setup and choose what each file holds first");
            return false;
        }
        if self.is_running() {
            self.say("Not prepared: wait for the run under way to end");
            return false;
        }
        let files = self.picture_files.files.clone();
        if let Some(problem) = problems(&files).into_iter().next() {
            self.say(&format!("Not prepared: {problem}"));
            return false;
        }
        let folder = psf_studio_core::tools::host::sources_folder(&store);
        let saved = picture_files(&folder).unwrap_or_default();
        let saved_marks = picture_marks(&folder);
        // The stacks first: stars and a comet stack need the input of
        // their channel, which a stack on the same list may bring.
        let mut ordered: Vec<&ChosenStack> = files.iter().collect();
        ordered.sort_by_key(|file| file.holds != Holds::Stack);
        for file in ordered {
            // What the picture already has as this needs nothing new.
            if saved.contains(&file.path) && Holds::of(&file.path, &saved_marks) == file.holds {
                continue;
            }
            if file.holds == Holds::Stack && matches!(file.read, Read::OneShotColor(_)) {
                self.say(&format!(
                    "Not prepared: {} is a one-shot-color stack, which is several channels. Open it as a picture of its own.",
                    file.name()
                ));
                return false;
            }
            let Ok(channels) = file
                .roles()
                .iter()
                .map(|role| psf_studio_core::color::role_name(*role))
                .collect::<Result<Vec<String>, _>>()
            else {
                self.say("Not prepared: a file's filter is not one a picture takes");
                return false;
            };
            // A stack of a channel the picture has takes the place of the
            // file that was that channel's stack: the input stays.
            let known = self.document.channels();
            let channels: Vec<String> = channels
                .into_iter()
                .filter(|channel| file.holds != Holds::Stack || !known.contains(channel))
                .collect();
            if let Err(why) = self.take_file_channels(&channels, file.holds) {
                self.say(&why.replacen("Not added", "Not prepared", 1));
                return false;
            }
        }
        // The run reads the document from its file.
        if let Err(why) = self.save_document_now() {
            self.say(&format!("Not prepared: the picture was not saved: {why}"));
            return false;
        }
        let (paths, modes, marks, roles) = choices(&files);
        let splits = paths
            .iter()
            .map(|file| super::open::split_of_file(file, &modes))
            .collect();
        let name = store
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let started = self.prepare_files_here(
            &name,
            paths,
            splits,
            marks,
            roles,
            Some(self.picture_files.cover),
        );
        self.picture_files.applying = started;
        started
    }

    /// Asks which stack files to add to Setup's list for the open picture.
    pub(super) fn pick_picture_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add input".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.add_input_files(files);
                this.refresh_canvas();
                cx.notify();
            });
        })
        .detach();
    }

    /// Setup's list of the open picture's stack files, for the control
    /// socket: each file with what it holds, whether a person changed the
    /// list, and why the picture cannot be prepared from it as it stands.
    pub(super) fn control_picture_files(&mut self) -> serde_json::Value {
        self.follow_picture_files();
        let list = &self.picture_files;
        serde_json::json!({
            "files": list.files.iter().map(|file| serde_json::json!({
                "file": file.path,
                "in_the_picture": file.kept,
                "one_shot_color": matches!(file.read, Read::OneShotColor(_)),
                "channels": file.roles().iter().map(|role| role.input_name()).collect::<Vec<_>>(),
                "holds": file.holds,
                "holds_can_change": !file.shown,
            })).collect::<Vec<_>>(),
            "changed": list.edited,
            "problems": problems(&list.files),
            "fusing": fusing(&list.files, super::settings::star_catalog_installed),
            "fused": self.fused_sentences(),
            "cover": list.cover,
        })
    }

    /// How each fused stack of the open picture was made, a sentence or
    /// more for each: the channel, each file's share, and what the fusion
    /// warned of.
    pub(super) fn fused_sentences(&self) -> Vec<String> {
        let Some(store) = self.store_path() else {
            return Vec::new();
        };
        let folder = psf_studio_core::tools::host::sources_folder(store);
        psf_studio_core::prepare::picture_fused_stacks(&folder)
            .into_iter()
            .filter_map(|(role, stack)| {
                let fused = super::fuse_files::summary_of(&stack)?;
                let mut sentences = vec![format!("{}: {}", role.label(), fused.sentence())];
                sentences.extend(fused.notes);
                Some(sentences.join(" "))
            })
            .collect()
    }

    /// Setup's block for the stack files of a picture from files: a row
    /// for each file with what it holds, the button that adds files, and
    /// the button that prepares the picture again from the list.
    pub(super) fn setup_files_block(&self, cx: &mut Context<Self>) -> Option<Panel> {
        let list = &self.picture_files;
        if list.files.is_empty() || list.store.as_deref() != self.store_path() {
            return None;
        }
        let rows: Vec<AnyElement> = list
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| self.stack_file_row(Listed::OpenPicture, index, file, cx))
            .collect();
        let problems = problems(&list.files);
        let ready = list.edited && problems.is_empty();
        let prepare = Self::button("Prepare the picture again", "setup-files-apply", false);
        Some(
            Panel::of_cards()
                .named("Stack files")
                .child(Self::note(
                    "What each file of this picture holds. Add a stacked file, then choose what it holds. Prepare the picture again applies the list.",
                ))
                .children(rows)
                .children(
                    problems
                        .iter()
                        .map(|problem| div().text_xs().child(SharedString::from(problem.clone()))),
                )
                .children(
                    // What a changed list would fuse, or how the picture's
                    // fused stacks were made.
                    match list.edited {
                        true => fusing(&list.files, super::settings::star_catalog_installed),
                        false => self.fused_sentences(),
                    }
                    .into_iter()
                    .map(|note| Self::note(SharedString::from(note))),
                )
                .children(self.cover_row(Listed::OpenPicture, cx))
                .child(
                    Self::action_line()
                        .child(
                            Self::button("Add input from a file…", "setup-files-add", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_picture_files(cx);
                                    cx.notify();
                                })),
                        )
                        .child(if ready {
                            Self::main_action(prepare).on_click(cx.listener(|this, _, _, cx| {
                                this.apply_picture_files();
                                cx.notify();
                            }))
                        } else {
                            // Disabled until the list changed and has no
                            // problems.
                            unavailable(prepare)
                        })
                        .children(list.edited.then(|| {
                            Self::act(
                                "Discard changes",
                                "setup-files-discard",
                                false,
                                cx,
                                |this| this.discard_picture_file_changes(),
                            )
                        })),
                )
                .children(list.edited.then(|| {
                    Self::note(
                        "Not applied yet. Prepare the picture again keeps your layers and steps.",
                    )
                })),
        )
    }

    /// Asks which stack files to add to the list.
    pub(super) fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.add_stack_files(files);
                cx.notify();
            });
        })
        .detach();
    }

    /// The list of stack files, for the control socket.
    pub(super) fn control_stack_files(&self) -> serde_json::Value {
        let files = &self.new_picture.files;
        serde_json::json!({
            "files": files.iter().map(|file| serde_json::json!({
                "file": file.path,
                "one_shot_color": matches!(file.read, Read::OneShotColor(_)),
                "channels": file.roles().iter().map(|role| role.input_name()).collect::<Vec<_>>(),
                "holds": file.holds,
                "stars": file.holds == Holds::Stars,
                "unreadable": match &file.read {
                    Read::Unreadable(why) => Some(why.clone()),
                    _ => None,
                },
            })).collect::<Vec<_>>(),
            "problems": problems(files),
            "fusing": fusing(files, super::settings::star_catalog_installed),
            "cover": self.new_picture.cover,
        })
    }

    /// The row of one stack file on a list: its name and folder, and the
    /// choices a person has for it.
    fn stack_file_row(
        &self,
        list: Listed,
        index: usize,
        file: &ChosenStack,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        struct Ids {
            remove: &'static str,
            role: &'static str,
            mode: &'static str,
            holds: &'static str,
        }
        let ids = match list {
            Listed::NewPicture => Ids {
                remove: "start-file-remove",
                role: "start-file-role",
                mode: "start-file-mode",
                holds: "start-file-holds",
            },
            Listed::OpenPicture => Ids {
                remove: "setup-file-remove",
                role: "setup-file-role",
                mode: "setup-file-mode",
                holds: "setup-file-holds",
            },
        };
        let plain = |words: &'static str| div().pt(gpui::px(3.0)).child(words);
        let path = file.path.clone();
        let folder = file
            .path
            .parent()
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        let mut row = ListRow::new(file.name()).strong().note(folder);
        if !file.kept {
            let path = path.clone();
            row = row.end(Self::trash(
                (ids.remove, index),
                "Remove from the list",
                "Deletes no files",
                cx,
                move |this| this.remove_listed_files(list, Some(&path)),
            ));
        }
        match &file.read {
            Read::Unreadable(why) => {
                row = row.child(Self::note(SharedString::from(format!(
                    "This file could not be read: {why}"
                ))));
            }
            // The channel and the split of a file the picture already
            // has are the picture's.
            Read::Channel(read) if file.kept => {
                let label = file.role.or(*read).map_or("Not known", |role| role.label());
                row = row.child(SettingRow::new("Channel", plain(label)));
            }
            Read::OneShotColor(suggested) if file.kept => {
                let chosen = file.mode.unwrap_or(*suggested);
                row = row.child(SettingRow::new("Split into", plain(mode_words(chosen))));
            }
            Read::Channel(read) => {
                let chosen = file.role.or(*read);
                let buttons = ROLES.iter().enumerate().map(|(at, role)| {
                    let (path, role) = (path.clone(), *role);
                    Self::act(
                        role.label(),
                        (ids.role, index * ROLES.len() + at),
                        chosen == Some(role),
                        cx,
                        move |this| {
                            this.set_listed_file(list, &path, |file| file.role = Some(role));
                        },
                    )
                });
                row = row.child(SettingRow::new(
                    "Channel",
                    Self::choice_flow().children(buttons),
                ));
                if read.is_none() && file.role.is_none() {
                    row = row.child(Self::note(
                        "Neither the FILTER header nor the file's name gives a channel. Choose one.",
                    ));
                }
            }
            Read::OneShotColor(suggested) => {
                let chosen = file.mode.unwrap_or(*suggested);
                let buttons = OscMode::ALL.iter().enumerate().map(|(at, mode)| {
                    let (path, mode) = (path.clone(), *mode);
                    Self::act(
                        mode_words(mode),
                        (ids.mode, index * OscMode::ALL.len() + at),
                        chosen == mode,
                        cx,
                        move |this| {
                            this.set_listed_file(list, &path, |file| file.mode = Some(mode));
                        },
                    )
                });
                row = row
                    .child(SettingRow::new(
                        "Split into",
                        Self::choice_flow().children(buttons),
                    ))
                    .child(Self::note(SharedString::from(format!(
                        "A one-shot-color stack. {}",
                        chosen.help()
                    ))));
            }
        }
        if !matches!(file.read, Read::Unreadable(_)) {
            let holds = if file.shown {
                // The file's name or its headers show what it holds.
                SettingRow::new("Holds", plain(file.holds.label()))
            } else {
                let contents = Holds::ALL.into_iter().enumerate().map(|(at, holds)| {
                    let path = path.clone();
                    Self::act(
                        holds.label(),
                        (ids.holds, index * Holds::ALL.len() + at),
                        file.holds == holds,
                        cx,
                        move |this| {
                            this.set_listed_file(list, &path, |file| file.holds = holds);
                        },
                    )
                });
                SettingRow::new("Holds", Self::choice_flow().children(contents))
            };
            row = row.child(holds.note(file.holds.help().unwrap_or_default()));
        }
        row.into_any_element()
    }

    /// The start page's block for a picture from stack files: the button
    /// that adds files, a row of choices for each file on the list, and the
    /// button that opens the picture.
    pub(super) fn stack_files_block(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let files = &self.new_picture.files;
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            Self::action_line()
                .child(
                    Self::button("Add stack files…", "start-files", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.pick_files(cx);
                            cx.notify();
                        },
                    )),
                )
                .children((files.len() > 1).then(|| {
                    Self::act("Remove all", "start-files-clear", false, cx, |this| {
                        this.remove_stack_files(None)
                    })
                }))
                .into_any_element(),
        );
        rows.push(
            Self::note(
                "Add one stacked FITS or XISF file for each filter. Several stacks of one filter are fused into one.",
            )
            .into_any_element(),
        );
        if files.is_empty() {
            return rows;
        }
        for (index, file) in files.iter().enumerate() {
            rows.push(self.stack_file_row(Listed::NewPicture, index, file, cx));
        }
        let problems = problems(files);
        let ready = problems.is_empty();
        for problem in &problems {
            rows.push(
                div()
                    .text_xs()
                    .child(SharedString::from(problem.clone()))
                    .into_any_element(),
            );
        }
        for note in fusing(files, super::settings::star_catalog_installed) {
            rows.push(Self::note(SharedString::from(note)).into_any_element());
        }
        rows.extend(self.cover_row(Listed::NewPicture, cx));
        let open = Self::button("Open picture", "start-files-open", false);
        rows.push(
            Self::action_line()
                .child(if ready {
                    Self::main_action(open).on_click(cx.listener(|this, _, _, cx| {
                        // When a run is under way the top bar gives the
                        // reason this one did not start.
                        this.open_chosen_stacks();
                        cx.notify();
                    }))
                } else {
                    // Disabled until the list has no problems.
                    unavailable(open)
                })
                .into_any_element(),
        );
        if ready {
            rows.push(
                Self::note(SharedString::from(format!(
                    "Channels: {}. {}",
                    channels_line(files),
                    if share_a_canvas(files) {
                        "Every channel is placed on the same pixels."
                    } else {
                        "Files are registered to the first stack."
                    }
                )))
                .into_any_element(),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(name: &str, read: Read) -> ChosenStack {
        ChosenStack {
            path: PathBuf::from(format!("/stacks/{name}")),
            read,
            optics: Optics::default(),
            role: None,
            mode: None,
            holds: Holds::Stack,
            shown: false,
            kept: false,
        }
    }

    #[test]
    fn a_list_is_ready_when_every_file_has_a_channel_of_its_own() {
        let ha = stack("M42_Ha.fits", Read::Channel(Some(StackColorRole::Ha)));
        let oiii = stack("M42_OIII.fits", Read::Channel(Some(StackColorRole::Oiii)));
        let files = [ha.clone(), oiii.clone()];
        assert!(problems(&files).is_empty());
        assert_eq!(channels_line(&files), "H-alpha, OIII");

        // A file whose header and name give no channel needs one chosen.
        let mut unknown = stack("integration.fits", Read::Channel(None));
        let asked = problems(&[ha.clone(), unknown.clone()]);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].starts_with("Choose the channel of integration.fits"));
        assert!(unknown.roles().is_empty());
        unknown.role = Some(StackColorRole::Sii);
        assert!(problems(&[ha.clone(), unknown.clone()]).is_empty());
        let (files, modes, marks, roles) = choices(&[ha.clone(), unknown.clone()]);
        assert_eq!(files.len(), 2);
        assert!(modes.is_empty() && marks.stars.is_empty() && marks.comets.is_empty());
        assert_eq!(roles.get(&unknown.path), Some(&StackColorRole::Sii));

        // A one-shot-color stack gives the channels of its split.
        let mut color = stack("M42_OSC.fits", Read::OneShotColor(OscMode::Rgb));
        assert!(problems(&[ha.clone(), color.clone()]).is_empty());
        color.mode = Some(OscMode::HaOiii);
        assert_eq!(
            choices(&[color.clone()]).1.get(&color.path),
            Some(&OscMode::HaOiii)
        );
    }

    /// Setup's list starts from the picture's sources folder: each file
    /// with the channel and what it holds as the picture has them. What a
    /// file already holds as stars or a comet stack stays, and so does a
    /// stack Studio made from light frames; a plain stack can be marked.
    #[test]
    fn setups_list_starts_from_the_pictures_sources() {
        use psf_studio_core::prepare::{PATHS_FILE, SOURCES_FILE};
        let here = tempfile::tempdir().unwrap();
        let sources = here.path().join("M42.sources");
        std::fs::create_dir_all(&sources).unwrap();
        let stacked = here.path().join("M42.stacking").join("stacks");
        let file = |name: &str| here.path().join(name);
        std::fs::write(
            sources.join(SOURCES_FILE),
            serde_json::json!([
                { "role": "ha", "job_id": "a", "group_index": 0 },
                { "role": "ha", "job_id": "b", "group_index": 0, "stars": true },
                { "role": "red", "job_id": "c", "group_index": 0 },
                { "role": "oiii", "job_id": "d", "group_index": 0 },
            ])
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            sources.join(PATHS_FILE),
            serde_json::json!({
                "a": file("M42_Ha.fits"),
                "b": file("removed.fits"),
                "c": file("integration.fits"),
                "d": stacked.join("M42_OIII.fits"),
            })
            .to_string(),
        )
        .unwrap();
        let list = saved_picture_files(&sources, &stacked);
        let listed: Vec<_> = list
            .iter()
            .map(|file| (file.name(), file.role, file.holds, file.shown, file.kept))
            .collect();
        assert_eq!(
            listed,
            [
                (
                    "M42_Ha.fits".to_string(),
                    Some(StackColorRole::Ha),
                    Holds::Stack,
                    false,
                    true
                ),
                (
                    "removed.fits".to_string(),
                    Some(StackColorRole::Ha),
                    Holds::Stars,
                    true,
                    true
                ),
                // A channel a person chose is the file's channel here too.
                (
                    "integration.fits".to_string(),
                    Some(StackColorRole::Red),
                    Holds::Stack,
                    false,
                    true
                ),
                (
                    "M42_OIII.fits".to_string(),
                    Some(StackColorRole::Oiii),
                    Holds::Stack,
                    true,
                    true
                ),
            ]
        );
        // A picture from a server lists no files.
        assert!(saved_picture_files(&here.path().join("none.sources"), &stacked).is_empty());
    }

    /// Two stacks of one channel are not a problem: Studio fuses them, and
    /// the list says so, with what is missing when the star catalog is.
    #[test]
    fn several_stacks_of_a_channel_are_fused() {
        let wide = stack("wide_Ha.fits", Read::Channel(Some(StackColorRole::Ha)));
        let narrow = stack("narrow_Ha.fits", Read::Channel(Some(StackColorRole::Ha)));
        let oiii = stack("wide_OIII.fits", Read::Channel(Some(StackColorRole::Oiii)));
        let files = [wide.clone(), narrow.clone(), oiii.clone()];
        assert!(problems(&files).is_empty());
        assert_eq!(channels_line(&files), "H-alpha, OIII");
        assert_eq!(
            fusing(&files, || true),
            ["wide_Ha.fits and narrow_Ha.fits are both H-alpha stacks. Studio fuses them into one stack: each counts by how sharp and how clean it is."]
        );
        let missing = fusing(&files, || false);
        assert!(
            missing[0].contains("needs the star catalog, which is not installed")
                && missing[0].ends_with("or leave one H-alpha stack on the list."),
            "{missing:?}"
        );
        // The catalog is asked for only when something is fused.
        assert!(fusing(&[wide.clone(), oiii.clone()], || unreachable!()).is_empty());

        // One stack for each channel, from telescopes with different pixel
        // scales, is placed on the same pixels.
        let scaled = |file: &ChosenStack, scale| ChosenStack {
            optics: Optics {
                scale: Some(scale),
                ..Optics::default()
            },
            ..file.clone()
        };
        let apart = [scaled(&wide, 1.2), scaled(&oiii, 1.0)];
        assert!(share_a_canvas(&apart));
        assert!(fusing(&apart, || true)[0].contains("places them on the same pixels"));
        assert!(fusing(&apart, || false)[0].contains("may need the star catalog"));
        let alike = [scaled(&wide, 1.2), scaled(&oiii, 1.19)];
        assert!(fusing(&alike, || unreachable!()).is_empty());

        // A one-shot-color stack's channel is fused with a mono stack of it.
        let mut color = stack("M42_OSC.fits", Read::OneShotColor(OscMode::HaOiii));
        color.mode = Some(OscMode::HaOiii);
        let third = stack("third_Ha.fits", Read::Channel(Some(StackColorRole::Ha)));
        let mixed = [wide.clone(), color, third];
        assert!(problems(&mixed).is_empty());
        let said = fusing(&mixed, || true);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with(
                "wide_Ha.fits, M42_OSC.fits and third_Ha.fits are all H-alpha stacks."
            ),
            "{said:?}"
        );

        // Stars and a comet stack belong to one stack, not to a fused one.
        let mut stars = stack(
            "wide_Ha_stars.fits",
            Read::Channel(Some(StackColorRole::Ha)),
        );
        stars.holds = Holds::Stars;
        let asked = problems(&[wide.clone(), narrow.clone(), stars.clone()]);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(
            asked[0].starts_with("wide_Ha_stars.fits holds the stars of H-alpha, and the list has several H-alpha stacks")
                && asked[0].ends_with("Leave one H-alpha stack on the list."),
            "{asked:?}"
        );
        stars.holds = Holds::Comet;
        let asked = problems(&[wide, narrow, stars]);
        assert!(
            asked[0].contains("is a H-alpha stack made on the comet"),
            "{asked:?}"
        );
    }

    #[test]
    fn stars_need_the_stack_they_were_taken_from() {
        let ha = stack("M42_Ha.fits", Read::Channel(Some(StackColorRole::Ha)));
        let mut stars = stack("M42_Ha_stars.fits", Read::Channel(Some(StackColorRole::Ha)));
        stars.holds = Holds::Stars;
        assert!(problems(&[ha.clone(), stars.clone()]).is_empty());
        assert_eq!(
            choices(&[ha.clone(), stars.clone()]).2.stars,
            [stars.path.clone()]
        );

        // A stack made on the comet is placed by its channel's stack made
        // on the stars, and a channel takes one of each.
        let mut comet = stack("M42_Ha_comet.fits", Read::Channel(Some(StackColorRole::Ha)));
        comet.holds = Holds::Comet;
        assert!(problems(&[ha.clone(), comet.clone()]).is_empty());
        assert_eq!(choices(&[ha, comet.clone()]).2.comets, [comet.path.clone()]);
        let unplaced = problems(&[comet.clone()]);
        assert!(
            unplaced[0].contains("no H-alpha stack made on the stars is on the list"),
            "{unplaced:?}"
        );

        let alone = problems(&[stars.clone()]);
        assert!(
            alone[0].contains("no H-alpha stack is on the list"),
            "{alone:?}"
        );

        let unreadable = stack("broken.fits", Read::Unreadable("not a frame".into()));
        let broken = problems(&[unreadable]);
        assert!(broken[0].contains("could not be read"), "{broken:?}");
    }

    #[test]
    fn a_channel_is_recognized_by_the_name_a_picture_saves() {
        assert_eq!(role_named("ha"), Some(StackColorRole::Ha));
        assert_eq!(role_named(" Luminance "), Some(StackColorRole::Luminance));
        assert_eq!(role_named("violet"), None);
    }
}
