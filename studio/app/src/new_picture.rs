//! The start page's builder for a picture from stack files.
//!
//! A person adds stack files and sees, for each one, what Studio read from
//! it: the channel its FILTER header or its name gives, or that it is a
//! one-shot-color stack. Each row has the choices the file does not settle:
//! the channel, how a one-shot-color stack is split, and whether the file
//! holds a stack or the stars of one. **Open picture** prepares the picture
//! from the list as it stands.

use super::open::Holds;
use super::panes::{CONTROL, QUIET};
use super::Studio;
use gpui::{div, prelude::*, rgb, AnyElement, Context, PathPromptOptions, SharedString};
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
    for holds in Holds::ALL {
        let listed = of(holds);
        for (at, (role, file)) in listed.iter().enumerate() {
            if let Some((_, first)) = listed[..at].iter().find(|(other, _)| other == role) {
                let (first, file, role) = (first.name(), file.name(), role.label());
                problems.push(match holds {
                    Holds::Stars => format!(
                        "{first} and {file} are both the stars of {role}. A stack takes one file of stars: remove one, or change its channel."
                    ),
                    Holds::Comet => format!(
                        "{first} and {file} are both {role} stacks made on the comet. A picture takes one for each channel: remove one, or change its channel."
                    ),
                    Holds::Stack => format!(
                        "{first} and {file} are both {role} stacks. A picture takes one stack for each channel: remove one, or change its channel."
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
    if !files.is_empty() && stacks.is_empty() && problems.is_empty() {
        problems.push(
            "Add at least one stack: every file on the list holds stars or a comet stack."
                .to_string(),
        );
    }
    problems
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

    /// Changes the stack file `path` on the list. Returns whether the file
    /// is on the list.
    pub(super) fn set_stack_file(
        &mut self,
        path: &Path,
        change: impl FnOnce(&mut ChosenStack),
    ) -> bool {
        match self
            .new_picture
            .files
            .iter_mut()
            .find(|file| file.path == path)
        {
            Some(file) => {
                change(file);
                true
            }
            None => false,
        }
    }

    /// Takes the stack file `path` off the list, or every file with `None`.
    pub(super) fn remove_stack_files(&mut self, path: Option<&Path>) {
        match path {
            Some(path) => self.new_picture.files.retain(|file| file.path != path),
            None => self.new_picture.files.clear(),
        }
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
        self.open_files_as(files, &modes, &marks, &roles)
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
        })
    }

    /// The start page's block for a picture from stack files: the button
    /// that adds files, a row of choices for each file on the list, and the
    /// button that opens the picture.
    pub(super) fn stack_files_block(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let files = &self.new_picture.files;
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .flex()
                .gap_2()
                .child(
                    Self::button("Add stack files…", "start-files", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.pick_files(cx);
                            cx.notify();
                        },
                    )),
                )
                .when(files.len() > 1, |line| {
                    line.child(Self::act(
                        "Remove all",
                        "start-files-clear",
                        false,
                        cx,
                        |this| this.remove_stack_files(None),
                    ))
                })
                .into_any_element(),
        );
        rows.push(
            Self::note(
                "Add one stacked FITS or XISF file for each filter. Studio reads each file's channel from its FILTER header, or from its name (such as M42_Ha.fits), and you can change it in the list. The files are read where they are and are not changed.",
            )
            .into_any_element(),
        );
        if files.is_empty() {
            return rows;
        }
        let choice = |label: &'static str, controls: gpui::Div| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(gpui::px(70.0))
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .child(label),
                )
                .child(controls.flex().flex_wrap().gap_1().text_xs())
        };
        for (index, file) in files.iter().enumerate() {
            let path = file.path.clone();
            let folder = file
                .path
                .parent()
                .map(|folder| folder.display().to_string())
                .unwrap_or_default();
            let mut row = div()
                .flex()
                .flex_col()
                .gap_1()
                .py_2()
                .border_b_1()
                .border_color(rgb(CONTROL))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(SharedString::from(file.name())),
                                )
                                .child(Self::note(SharedString::from(folder))),
                        )
                        .child(div().flex_none().text_xs().child(Self::act(
                            "Remove",
                            ("start-file-remove", index),
                            false,
                            cx,
                            {
                                let path = path.clone();
                                move |this| this.remove_stack_files(Some(&path))
                            },
                        ))),
                );
            match &file.read {
                Read::Unreadable(why) => {
                    row = row.child(Self::note(SharedString::from(format!(
                        "This file could not be read: {why}"
                    ))));
                }
                Read::Channel(read) => {
                    let chosen = file.role.or(*read);
                    let buttons = ROLES.iter().enumerate().map(|(at, role)| {
                        let (path, role) = (path.clone(), *role);
                        Self::act(
                            role.label(),
                            ("start-file-role", index * ROLES.len() + at),
                            chosen == Some(role),
                            cx,
                            move |this| {
                                this.set_stack_file(&path, |file| file.role = Some(role));
                            },
                        )
                    });
                    row = row.child(choice("Channel", div().children(buttons)));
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
                            ("start-file-mode", index * OscMode::ALL.len() + at),
                            chosen == mode,
                            cx,
                            move |this| {
                                this.set_stack_file(&path, |file| file.mode = Some(mode));
                            },
                        )
                    });
                    row = row
                        .child(choice("Split into", div().children(buttons)))
                        .child(Self::note(SharedString::from(format!(
                            "A one-shot-color stack. {}",
                            chosen.help()
                        ))));
                }
            }
            if !matches!(file.read, Read::Unreadable(_)) {
                if file.shown {
                    // The file's name or its headers show what it holds.
                    row = row.child(choice("Holds", div().text_xs().child(file.holds.label())));
                } else {
                    let contents = Holds::ALL.into_iter().enumerate().map(|(at, holds)| {
                        let path = path.clone();
                        Self::act(
                            holds.label(),
                            ("start-file-holds", index * Holds::ALL.len() + at),
                            file.holds == holds,
                            cx,
                            move |this| {
                                this.set_stack_file(&path, |file| file.holds = holds);
                            },
                        )
                    });
                    row = row.child(choice("Holds", div().children(contents)));
                }
                if let Some(help) = file.holds.help() {
                    row = row.child(Self::note(help));
                }
            }
            rows.push(row.into_any_element());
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
        let open = Self::button("Open picture", "start-files-open", false);
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_3()
                .pt_1()
                .child(if ready {
                    open.on_click(cx.listener(|this, _, _, cx| {
                        // When a run is under way the top bar gives the
                        // reason this one did not start.
                        this.open_chosen_stacks();
                        cx.notify();
                    }))
                } else {
                    // Disabled until the list has no problems.
                    open.cursor_default().opacity(0.45)
                })
                .when(ready, |line| {
                    line.child(Self::note(SharedString::from(format!(
                        "The picture's channels: {}. Studio registers the files to the first stack.",
                        channels_line(files)
                    ))))
                })
                .into_any_element(),
        );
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
            role: None,
            mode: None,
            holds: Holds::Stack,
            shown: false,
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

        // Two stacks of one channel: one of them has to change.
        unknown.role = Some(StackColorRole::Ha);
        let twice = problems(&[ha.clone(), unknown]);
        assert!(twice[0].contains("both H-alpha stacks"), "{twice:?}");

        // A one-shot-color stack gives the channels of its split, which
        // can be a channel another file already gives.
        let mut color = stack("M42_OSC.fits", Read::OneShotColor(OscMode::Rgb));
        assert!(problems(&[ha.clone(), color.clone()]).is_empty());
        color.mode = Some(OscMode::HaOiii);
        assert!(!problems(&[ha, color.clone()]).is_empty());
        assert_eq!(
            choices(&[color.clone()]).1.get(&color.path),
            Some(&OscMode::HaOiii)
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
