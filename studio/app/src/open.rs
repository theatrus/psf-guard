//! Opening a picture from inside Studio.
//!
//! A picture is opened from stack files a person picks, or from a link a
//! PSF Guard page sends: `psf-studio://open?server=…&db=…&project=…&target=…`.
//! Studio fetches, registers and prepares the stacks itself, with the code
//! PSF Guard prepares pictures with, from `psf-studio-core`, and runs the
//! document's processing tools on this computer. It then shows the picture
//! it prepared.
//!
//! Pictures are kept in Studio's own folder, never beside a person's
//! stacks: a store and a document per picture. Opening the same target or
//! the same files again finds the same picture, with its document as it
//! was left.

use super::Studio;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::osc::{OscMode, OscSplit};
use psf_studio_core::prepare::{
    default_split_of_file, is_comet_stack_file, is_starless_file_name, is_stars_file_name,
    FileMarks,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// The links the system has handed this program and no window has taken
/// yet.
static LINKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keeps links for the window to open. Given to the application before it
/// runs, so a link that starts the program is not lost.
pub fn keep_links(links: Vec<String>) {
    LINKS.lock().expect("links").extend(links);
}

/// Whether a link is waiting for a window to open it.
pub(super) fn links_waiting() -> bool {
    !LINKS.lock().expect("links").is_empty()
}

/// The folder Studio keeps its pictures in.
pub(super) fn pictures_folder() -> PathBuf {
    super::servers::settings_folder().join("pictures")
}

/// A name for a picture's files: letters, digits, dashes and underscores.
pub(super) fn file_name(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// The value of one field of a link's query, with its escapes undone.
fn field(query: &str, name: &str) -> Option<String> {
    let value = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)?
        .1;
    let bytes = value.as_bytes();
    let mut text = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' if at + 2 < bytes.len() => {
                let code = std::str::from_utf8(&bytes[at + 1..at + 3]).ok()?;
                text.push(u8::from_str_radix(code, 16).ok()?);
                at += 3;
            }
            b'+' => {
                text.push(b' ');
                at += 1;
            }
            byte => {
                text.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(text).ok()
}

/// What a link asks Studio to open.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TargetLink {
    pub server: String,
    pub database: String,
    pub project: i32,
    pub target: i32,
    /// A one-time ticket from a signed-in click, which Studio trades for a
    /// token when it is not connected to the server yet.
    pub ticket: Option<String>,
    /// The Studio document to open; the target's latest when there is none.
    pub document: Option<String>,
}

/// Reads a `psf-studio://open?…` link. `None` for any other text.
pub(super) fn target_link(link: &str) -> Option<TargetLink> {
    let query = link.strip_prefix("psf-studio://open?")?;
    let server = field(query, "server")?;
    // A link opens stacks on a server over HTTP, and nothing else.
    if !(server.starts_with("http://") || server.starts_with("https://")) {
        return None;
    }
    Some(TargetLink {
        server,
        database: field(query, "db")?,
        project: field(query, "project")?.parse().ok()?,
        target: field(query, "target")?.parse().ok()?,
        ticket: field(query, "ticket").filter(|ticket| !ticket.is_empty()),
        document: field(query, "document").filter(|document| !document.is_empty()),
    })
}

/// The name of a server target's picture: the server and the database as
/// given are part of it, so two servers' targets never share one picture.
pub(super) fn target_picture_name(link: &TargetLink) -> String {
    let identity = {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(format!("{}\0{}", link.server, link.database));
        hash.iter()
            .take(4)
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    file_name(&format!(
        "{}-p{}-t{}-{identity}",
        link.database, link.project, link.target
    ))
}

impl Studio {
    /// Opens a target's channel stacks from a PSF Guard server as the
    /// picture `name`, with the server's token when it signs people in.
    /// The stacks that have not changed since the picture was last
    /// prepared are not downloaded again, and a picture with none changed
    /// opens as it is. Returns whether the job started.
    pub(super) fn open_target_named(
        &mut self,
        link: &TargetLink,
        token: Option<String>,
        name: &str,
    ) -> bool {
        let folder = pictures_folder();
        let name = file_name(name);
        self.open_target_at(
            link,
            token,
            self.servers.stacks_from_wbpp,
            folder.join(format!("{name}.pgtiles")),
            folder.join(format!("{name}.json")),
        )
    }

    /// Opens a target's channel stacks as the picture at `store` and
    /// `document`: see [`Self::open_target_named`]. `wbpp` chooses the
    /// stacks WBPP made or the stacks PSF Guard made, and `None` keeps the
    /// maker the picture was opened from before.
    pub(super) fn open_target_at(
        &mut self,
        link: &TargetLink,
        token: Option<String>,
        wbpp: Option<bool>,
        store: std::path::PathBuf,
        document: std::path::PathBuf,
    ) -> bool {
        let open = super::target_open::TargetOpen {
            address: link.server.clone(),
            database: link.database.clone(),
            project: link.project,
            target: link.target,
            token,
            wbpp,
            store,
            document,
            host: self.tool_host(),
        };
        let opens = Some((open.store.clone(), open.document.clone()));
        self.start_job(opens, move |run| {
            super::target_open::open_target(&open, run)
        })
    }

    /// Opens stack files, each file's channel read from its FILTER header
    /// or its name. A file is one channel's stack, or a one-shot-color
    /// stack, which is split into channels the way its filter suggests.
    /// Returns whether the run that prepares them started.
    ///
    /// The one-shot-color stacks among `files` that `modes` lists are split
    /// in the mode it gives. The files among them that `marks` lists as
    /// stars are taken as the stars of their channel's stack, as a file
    /// named for its stars is ([`is_stars_file_name`]), and those it lists
    /// as comets are taken as stacks made on a comet, as a file whose
    /// headers record its comet is ([`is_comet_stack_file`]).
    ///
    /// A file in `roles` is the stack of the channel it gives there,
    /// whatever its FILTER header and its name suggest.
    ///
    /// The same files are the same picture, and a one-shot-color stack in
    /// another mode than its filter suggests is another picture: its inputs
    /// differ, so it has a document and a store of its own. So is a file
    /// opened as another channel than its header and name give.
    pub(super) fn open_files_as(
        &mut self,
        mut files: Vec<PathBuf>,
        modes: &BTreeMap<PathBuf, OscMode>,
        marks: &FileMarks,
        roles: &BTreeMap<PathBuf, StackColorRole>,
    ) -> bool {
        if files.is_empty() {
            return false;
        }
        files.sort();
        let splits: Vec<Option<OscSplit>> = files
            .iter()
            .map(|file| split_of_file(file, modes))
            .collect();
        let identity = {
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            for (file, split) in files.iter().zip(&splits) {
                hash.update(file.to_string_lossy().as_bytes());
                hash.update([0]);
                if let Some(split) = split
                    && default_split_of_file(file).map_or(true, |(usual, _)| usual != *split)
                {
                    hash.update(split.key().as_bytes());
                    hash.update([0]);
                }
                // Stars a file's name does not say are stars, and a comet
                // its headers do not record.
                if marks.stars.contains(file) && !is_stars_file_name(file) {
                    hash.update(b"stars\0");
                }
                if marks.comets.contains(file) && !is_comet_stack_file(file) {
                    hash.update(b"comet\0");
                }
                if let Some(role) = role_of_file(file, roles)
                    && psf_studio_core::prepare::channel_of_file(file).ok() != Some(role)
                {
                    hash.update(role.input_name().as_bytes());
                    hash.update([0]);
                }
            }
            hash.finalize()
                .iter()
                .take(6)
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        let stem = files[0].file_stem().map_or_else(
            || "picture".into(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        let name = format!("{stem}-{identity}");
        self.prepare_files_here(&name, files, splits, marks.clone(), roles.clone())
    }

    /// Opens the open picture's stack files with the one-shot-color stack
    /// `file` split in `mode`: another picture, which this one stays beside.
    /// Returns whether the run that prepares it started.
    pub(super) fn open_in_osc_mode(&mut self, file: &std::path::Path, mode: OscMode) -> bool {
        let Some(folder) = self
            .store_path()
            .map(psf_studio_core::tools::host::sources_folder)
        else {
            return false;
        };
        let Some(files) = psf_studio_core::prepare::picture_files(&folder) else {
            self.say("Not opened: this picture's stacks are not files on this computer");
            return false;
        };
        // The other one-shot-color stacks of the picture keep their modes.
        let mut modes: BTreeMap<PathBuf, OscMode> = psf_studio_core::prepare::osc_origins(&folder)
            .into_iter()
            .map(|origin| (origin.file, origin.split.mode))
            .collect();
        modes.insert(file.to_path_buf(), mode);
        let marks = psf_studio_core::prepare::picture_marks(&folder);
        let roles = psf_studio_core::prepare::picture_roles(&folder);
        self.open_files_as(files, &modes, &marks, &roles)
    }

    /// Prepares the picture `name` from stack files in this program, on a
    /// thread of its own, and opens it when it is ready. `splits` gives,
    /// for each file that is a one-shot-color stack, how it is split,
    /// `marks` the files that hold the stars of a stack or are stacks made
    /// on a comet, and `roles` the channel of the files a person chose one
    /// for ([`prepare_files`]).
    /// Returns whether the job started.
    pub(super) fn prepare_files_here(
        &mut self,
        name: &str,
        files: Vec<PathBuf>,
        splits: Vec<Option<OscSplit>>,
        marks: FileMarks,
        roles: BTreeMap<PathBuf, StackColorRole>,
    ) -> bool {
        let folder = pictures_folder();
        let name = file_name(name);
        let store = folder.join(format!("{name}.pgtiles"));
        let document = folder.join(format!("{name}.json"));
        let opens = Some((store.clone(), document.clone()));
        let host = self.tool_host();
        self.start_job(opens, move |run| {
            let choices = FileChoices {
                splits: &splits,
                marks: &marks,
                roles: &roles,
                title: None,
            };
            prepare_files(&host, &files, &choices, &store, &document, run)
                .map_err(|error| format!("{error:#}"))
        })
    }

    /// Opens the links the system handed this program, one at a time.
    pub(super) fn follow_links(&mut self) {
        if self.is_running() {
            return;
        }
        // The newest link wins: links clicked while a picture was being
        // prepared would otherwise replace the picture one after another.
        let link = {
            let mut links = LINKS.lock().expect("links");
            let newest = links.pop();
            links.clear();
            newest
        };
        let Some(link) = link else {
            return;
        };
        match target_link(&link) {
            Some(target) => self.open_link(target),
            None => self.say("Not opened: the link does not name a target on a server"),
        }
    }
}

/// How the stack file `file` is split, when it is a one-shot-color stack:
/// in the mode `modes` gives for it, or as its filter suggests. `None` for
/// one channel's stack, and for a file that cannot be read, which preparing
/// the picture reports.
pub(super) fn split_of_file(
    file: &std::path::Path,
    modes: &BTreeMap<PathBuf, OscMode>,
) -> Option<OscSplit> {
    if psf_studio_core::osc::planes(file).ok()? != 3 {
        return None;
    }
    let whole = std::fs::canonicalize(file).ok();
    let asked = modes
        .get(file)
        .or_else(|| whole.as_ref().and_then(|whole| modes.get(whole)));
    match asked {
        Some(mode) => Some(OscSplit::of(*mode)),
        None => default_split_of_file(file).ok().map(|(split, _)| split),
    }
}

/// Whether a document asks for its colors to be calibrated: it has red,
/// green and blue, or lines whose narrowband filters are chosen, and its
/// Color calibration step is on. A step that is off, or whose settings turn
/// it off, asks for nothing.
pub(super) fn wants_calibration(picture: &crate::studio_model::Document) -> bool {
    use crate::studio_model::{flow_operations, StageKind, StepKind};
    use psf_studio_core::calibration::{narrowband_roles, StackColorCalibration};
    let channels = picture.channels();
    let has = |channel: &str| channels.iter().any(|own| own == channel);
    let rgb = ["red", "green", "blue"].into_iter().all(has);
    let step = picture
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == flow_operations::COLOR_CALIBRATION);
    let Some(step) = step else {
        return rgb;
    };
    let StepKind::Operation { settings, .. } = &step.kind else {
        return rgb && step.enabled;
    };
    let on = step.enabled && settings["enabled"].as_bool().unwrap_or(true);
    let lines = || {
        narrowband_roles(|role| has(role.input_name())).is_some()
            && serde_json::from_value::<StackColorCalibration>(settings.clone())
                .is_ok_and(|settings| settings.calibrates_lines())
    };
    on && (rgb || lines())
}

/// What a stack file holds for its channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Holds {
    /// The channel's stack.
    Stack,
    /// The stars of the channel's stack, removed in another program.
    Stars,
    /// The channel's stack made on a comet.
    Comet,
}

impl Holds {
    pub(super) const ALL: [Self; 3] = [Self::Stack, Self::Stars, Self::Comet];

    /// The choice's label.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Stack => "A stack",
            Self::Stars => "Stars only",
            Self::Comet => "A comet stack",
        }
    }

    /// What the picture does with a file that holds this, for a file that
    /// is not the channel's stack.
    pub(super) fn help(self) -> Option<&'static str> {
        match self {
            Self::Stack => None,
            Self::Stars => Some(
                "The stars of this channel's stack, removed in another program. The picture uses them as that input's stars.",
            ),
            Self::Comet => Some(
                "This channel's stack made on the comet. Studio places it by the stack of the same frames made on the stars.",
            ),
        }
    }

    /// What `file` itself shows it holds, when it does: a file named for
    /// its stars ([`is_stars_file_name`]), or a stack whose headers record
    /// its comet ([`is_comet_stack_file`]). A person's choice does not
    /// change these.
    pub(super) fn shown_by(file: &std::path::Path) -> Option<Self> {
        if is_stars_file_name(file) {
            Some(Self::Stars)
        } else if is_comet_stack_file(file) {
            Some(Self::Comet)
        } else {
            None
        }
    }

    /// What `file` holds: what it shows itself, or what `marks` lists it
    /// as, or a stack.
    pub(super) fn of(file: &std::path::Path, marks: &FileMarks) -> Self {
        Self::shown_by(file).unwrap_or_else(|| {
            let listed = |files: &[PathBuf]| files.iter().any(|listed| listed == file);
            if listed(&marks.stars) {
                Self::Stars
            } else if listed(&marks.comets) {
                Self::Comet
            } else {
                Self::Stack
            }
        })
    }
}

/// What a person chose about the stack files of a picture, where the
/// files do not say it themselves.
#[derive(Clone, Copy)]
pub(super) struct FileChoices<'a> {
    /// For each file, how it is split when it is a one-shot-color stack.
    pub splits: &'a [Option<OscSplit>],
    /// The files that hold the stars of a stack, besides those named for
    /// their stars ([`is_stars_file_name`]), and the stacks made on a
    /// comet, besides those whose headers record their comet
    /// ([`is_comet_stack_file`]).
    pub marks: &'a FileMarks,
    /// The channel of the files a person chose one for.
    pub roles: &'a BTreeMap<PathBuf, StackColorRole>,
    /// A new picture's title. Without one, the picture is titled after the
    /// first file's OBJECT header, or its name.
    pub title: Option<&'a str>,
}

/// The channel `roles` gives for `file`, listed under the path as given or
/// under its whole path.
pub(super) fn role_of_file(
    file: &std::path::Path,
    roles: &BTreeMap<PathBuf, StackColorRole>,
) -> Option<StackColorRole> {
    roles.get(file).copied().or_else(|| {
        let whole = std::fs::canonicalize(file).ok()?;
        roles
            .iter()
            .find(|(listed, _)| {
                **listed == whole || std::fs::canonicalize(listed).is_ok_and(|path| path == whole)
            })
            .map(|(_, role)| *role)
    })
}

/// Prepares a picture from stack files: its store at `store`, and its
/// document at `document`, which is kept when it is there already. Each
/// file's channel is the one `choices` gives for it, or comes from its
/// FILTER header or its name; a one-shot-color stack, a file `choices` has
/// a split for, gives the channels of its mode, each written as a stack
/// file in the store's sources folder. A file the marks of `choices` list
/// as stars, or one named for its stars ([`is_stars_file_name`]), holds
/// the stars of its channel's stack: they are that input's stars from the
/// start, as a star removal's are after it. A file the marks list as a
/// comet, or one whose headers record its comet
/// ([`is_comet_stack_file`]), is its channel's stack made on the comet:
/// the stacks made on the comet are the picture's second set, placed by
/// the stacks of their channels made on the stars, and a new picture
/// starts from the comet recipe. The document's tools run on `host`. `run`
/// shows what is being done, and stops the work when a person asks. The
/// files are listed in the sources folder, so Run tools can prepare the
/// picture again.
pub(super) fn prepare_files(
    host: &psf_studio_core::tools::host::LocalHost,
    files: &[PathBuf],
    choices: &FileChoices<'_>,
    store: &std::path::Path,
    document: &std::path::Path,
    run: &std::sync::Arc<Mutex<super::tools::Run>>,
) -> anyhow::Result<()> {
    let FileChoices {
        splits,
        marks,
        roles,
        title,
    } = *choices;
    use psf_studio_core::prepare::{
        channel_of_file, osc_stack_files, picture_document, picture_title, write_atomically,
        write_file_sources, StackFile,
    };
    if let Some(folder) = store.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let folder = psf_studio_core::tools::host::sources_folder(store);
    super::tools::set_line(run, "Reading the stack files");
    let canonical = |file: &std::path::Path| std::fs::canonicalize(file).ok();
    let marked = |listed: &[PathBuf], file: &std::path::Path| {
        canonical(file).is_some_and(|file| {
            listed
                .iter()
                .any(|listed| canonical(listed).is_some_and(|listed| listed == file))
        })
    };
    let mut stacks: Vec<StackFile> = Vec::new();
    for (at, file) in files.iter().enumerate() {
        let of_stars = is_stars_file_name(file) || marked(&marks.stars, file);
        // Stars are never a comet's.
        let of_comet = !of_stars && (marked(&marks.comets, file) || is_comet_stack_file(file));
        let of_file = match splits.get(at).and_then(Option::as_ref) {
            Some(split) => {
                super::tools::set_line(
                    run,
                    &format!(
                        "Splitting the one-shot-color stack {} into channels: {}",
                        file.display(),
                        split.mode.label()
                    ),
                );
                osc_stack_files(file, split, &folder)?
            }
            None => {
                let role = match role_of_file(file, roles) {
                    Some(role) => role,
                    None => channel_of_file(file).map_err(|error| {
                        error.context(
                            "Choose the file's channel on the start page, rename the file to end in its filter, such as M42_Ha.fits, or set its FILTER header",
                        )
                    })?,
                };
                vec![StackFile::new(role, file)?]
            }
        };
        for mut stack in of_file {
            stack.stars = of_stars;
            stack.comet = of_comet;
            if let Some(other) = stacks.iter().find(|other| {
                other.role == stack.role && other.stars == stack.stars && other.comet == stack.comet
            }) {
                if stack.stars {
                    anyhow::bail!(
                        "{} and {} are both the stars of {}: a stack takes one file of stars",
                        other.label,
                        stack.label,
                        stack.role.label()
                    );
                }
                if stack.comet {
                    anyhow::bail!(
                        "{} and {} are both stacks of {} made on the comet: a picture takes one \
                         per channel",
                        other.label,
                        stack.label,
                        stack.role.label()
                    );
                }
                anyhow::bail!(
                    "{} and {} are both {}: a picture takes one stack per channel",
                    other.label,
                    stack.label,
                    stack.role.label()
                );
            }
            stacks.push(stack);
        }
    }
    // A stack made on a comet is placed by its channel's stack made on the
    // stars from the same frames.
    if let Some(comet) = stacks.iter().find(|comet| {
        comet.comet
            && !stacks
                .iter()
                .any(|other| !other.stars && !other.comet && other.role == comet.role)
    }) {
        anyhow::bail!(
            "{} is a stack of {} made on the comet, and is placed by the stack of the same \
             frames made on the stars: open that stack with it",
            comet.label,
            comet.role.label()
        );
    }
    // The stacks before the stars, so the first file is a stack: its grid
    // is the picture's, and it is plate solved. The stacks made on a comet
    // come after the others: they are the picture's second set. A starless
    // stack, one with its stars in a file of their own or one named
    // starless, comes after the others: registration and a solve match
    // stars.
    let starred: Vec<_> = stacks
        .iter()
        .filter(|stack| stack.stars)
        .map(|stack| stack.role)
        .collect();
    stacks.sort_by_key(|stack| {
        let named = stack
            .osc
            .as_ref()
            .map_or(&stack.path, |origin| &origin.file);
        (
            stack.stars,
            stack.comet,
            starred.contains(&stack.role) || is_starless_file_name(named),
        )
    });
    let Some(first) = stacks.first() else {
        anyhow::bail!("no stack files were given");
    };
    if first.stars {
        anyhow::bail!(
            "{} holds stars alone: open the stack the stars were taken from with them",
            first.label
        );
    }
    // A channel split from a one-shot-color stack is named after the stack
    // it came from.
    let named = first
        .osc
        .as_ref()
        .map_or(&first.path, |origin| &origin.file);
    let header = seiza_image_io::read_header(named)?;
    let title = title.map_or_else(|| picture_title(&header.cards, named), str::to_string);
    let roles: Vec<_> = stacks
        .iter()
        .filter(|stack| !stack.stars)
        .map(|stack| stack.role)
        .collect();
    let saved = document.is_file().then_some(document);
    // The stacks made on a comet are the second set.
    let comet_set = stacks.iter().any(|stack| stack.comet).then_some(2);
    let mut picture = picture_document(&title, &roles, comet_set, saved)?;
    if saved.is_none() {
        // The filters the files record. A one-shot-color stack has none: its
        // sensor's own pixels are its filters.
        let recorded = stacks
            .iter()
            .filter(|stack| stack.osc.is_none())
            .map(|stack| (stack.role, stack.path.as_path()));
        psf_studio_core::filter_sets::FilterSets::of_stacks(recorded).start(&mut picture);
    }
    let prepare_stacks: Vec<_> = stacks.iter().map(StackFile::stack).collect();
    // The list of the files goes in first: color calibration reads the
    // first stack from it, and its plate solve is kept beside it.
    let size = {
        let frame = psf_studio_core::image_io::open_linear_frame(&first.path)?;
        (frame.image.width, frame.image.height)
    };
    write_file_sources(&folder, &stacks, size)?;
    // A file that cannot be solved, or a computer without the star
    // catalog, leaves the colors as stacked; the picture still opens.
    let solving = || super::tools::set_line(run, "Plate solving the first stack");
    match super::calibrate::solve_first_file(&picture, &first.path, &folder, &solving) {
        Ok(Some(said)) => super::tools::set_line(run, &said),
        Ok(None) => {}
        // A missing catalog is installed from Settings.
        Err(why) if super::settings::settings_installs(&why) => super::tools::set_line(
            run,
            &format!("Not plate solved: {why}. Install it in Settings, under Catalogs and models."),
        ),
        Err(why) => super::tools::set_line(run, &format!("Not plate solved: {why}")),
    }
    let shape = super::local_tools::prepare(
        host,
        &prepare_stacks,
        &picture,
        &folder,
        store,
        super::local_tools::MissingTool::LeavesTools,
        run,
    )
    .map_err(|error| {
        // A starless stack has no stars for registration to match.
        let starless = stacks.iter().find(|stack| {
            !stack.stars
                && is_starless_file_name(&stack.path)
                && !stacks
                    .iter()
                    .any(|other| other.stars && other.role == stack.role)
        });
        match starless {
            Some(stack) => error.context(format!(
                "{} is starless, and registration matches stars. Open it together with its \
                 stars, a file named like M42_Ha_stars.fits",
                stack.label
            )),
            None => error,
        }
    })?;
    debug_assert_eq!(size, (shape.width, shape.height));
    if saved.is_none() {
        super::target_open::fit_comet(&mut picture, store);
        write_atomically(document, picture.to_json())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::InputName;

    /// The choices of files opened as their headers and names give them.
    fn choices(splits: &[Option<OscSplit>]) -> FileChoices<'_> {
        static NO_ROLES: BTreeMap<PathBuf, StackColorRole> = BTreeMap::new();
        static NO_MARKS: FileMarks = FileMarks {
            stars: Vec::new(),
            comets: Vec::new(),
        };
        FileChoices {
            splits,
            marks: &NO_MARKS,
            roles: &NO_ROLES,
            title: None,
        }
    }

    /// A picture of lines alone is calibrated once their filters are
    /// chosen; with none chosen, its colors are the palette's.
    #[test]
    fn lines_are_calibrated_through_the_filters_chosen_for_them() {
        use psf_studio_core::filter_sets::FilterSets;
        use StackColorRole::{Blue, Green, Ha, Oiii, Red};
        let picture = |roles: &[StackColorRole]| {
            psf_studio_core::prepare::new_document("M 42", roles).unwrap()
        };
        let chosen = FilterSets {
            lrgb: None,
            narrowband: Some("chroma_3nm".to_string()),
        };
        let mut lines = picture(&[Ha, Oiii]);
        assert!(!wants_calibration(&lines));
        assert!(chosen.start(&mut lines));
        assert!(wants_calibration(&lines));
        // One line has nothing to be balanced with.
        let mut one = picture(&[Ha]);
        assert!(chosen.start(&mut one));
        assert!(!wants_calibration(&one));
        assert!(wants_calibration(&picture(&[Red, Green, Blue])));
    }

    #[test]
    fn opening_a_stack_again_keeps_the_document_in_a_path_with_spaces_and_unicode() {
        use seiza_fits::{write_f32_image, F32ImageData, HeaderValue, WriteHeaderCard};

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Nébuleuse L.fits");
        let (width, height) = (192, 128);
        let stars: Vec<(f32, f32)> = (0..24)
            .map(|at| ((12 + at * 37 % 168) as f32, (10 + at * 23 % 108) as f32))
            .collect();
        let mut seed = 7_u32;
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                let starlight: f32 = stars
                    .iter()
                    .map(|(cx, cy)| 0.6 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.0).exp())
                    .sum();
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                65535.0 * (0.05 + 0.02 * x / width as f32 + 0.002 * noise + starlight)
            })
            .collect();
        write_f32_image(
            &path,
            width,
            height,
            F32ImageData::Mono(&pixels),
            &[
                WriteHeaderCard::new("OBJECT", HeaderValue::String("M 42".into())),
                WriteHeaderCard::new("FILTER", HeaderValue::String("L".into())),
                WriteHeaderCard::new("IMAGETYP", HeaderValue::String("LIGHT".into())),
            ],
        )
        .unwrap();
        let workspace = folder.path().join("Studio pictures");
        let store = workspace.join("M 42.pgtiles");
        let document = workspace.join("M 42.json");

        let files = [path];
        // A computer with no tools prepares a picture that has none.
        let host = psf_studio_core::tools::host::LocalHost::with_rc_astro(None);
        let run = super::super::tools::Run::for_test();
        prepare_files(&host, &files, &choices(&[None]), &store, &document, &run).unwrap();
        let saved = std::fs::read_to_string(&document).unwrap();
        let mut picture = crate::studio_model::Document::from_json(&saved).unwrap();
        assert_eq!(picture.name, "M 42");
        picture.name = "Edited M 42".into();
        std::fs::write(&document, picture.to_json()).unwrap();

        prepare_files(&host, &files, &choices(&[None]), &store, &document, &run).unwrap();
        assert_eq!(
            std::fs::read_to_string(document).unwrap(),
            picture.to_json()
        );
        assert!(crate::store_tiles::open_store(&store).is_ok());

        // The file opened as a channel a person chose is that channel,
        // whatever its FILTER header gives, and the picture keeps the
        // choice for the next time it is prepared.
        let (store, document) = (workspace.join("red.pgtiles"), workspace.join("red.json"));
        let roles = BTreeMap::from([(files[0].clone(), StackColorRole::Red)]);
        let chosen = FileChoices {
            roles: &roles,
            ..choices(&[None])
        };
        prepare_files(&host, &files, &chosen, &store, &document, &run).unwrap();
        let picture =
            crate::studio_model::Document::from_json(&std::fs::read_to_string(&document).unwrap())
                .unwrap();
        assert_eq!(picture.channels(), ["red"]);
        let sources = psf_studio_core::tools::host::sources_folder(&store);
        assert_eq!(
            role_of_file(
                &files[0],
                &psf_studio_core::prepare::picture_roles(&sources)
            ),
            Some(StackColorRole::Red)
        );
    }

    /// Writes a 192 by 128 stack of `filter` to `path`: a field of stars,
    /// or, with `comet`, the comet's coma there and no stars, as a stack
    /// made on the comet keeps it. With `cards`, its headers record the
    /// comet.
    fn write_comet_field(
        path: &std::path::Path,
        filter: &str,
        comet: Option<(f32, f32)>,
        cards: bool,
    ) {
        use seiza_fits::{write_f32_image, F32ImageData, HeaderValue, WriteHeaderCard};
        let (width, height) = (192, 128);
        let stars: Vec<(f32, f32)> = (0..24)
            .map(|at| ((12 + at * 37 % 168) as f32, (10 + at * 23 % 108) as f32))
            .collect();
        let mut seed = 7_u32;
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                let light: f32 = match comet {
                    Some((cx, cy)) => 0.4 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 32.0).exp(),
                    None => stars
                        .iter()
                        .map(|(cx, cy)| 0.6 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.0).exp())
                        .sum(),
                };
                65535.0 * (0.05 + 0.02 * x / width as f32 + 0.002 * noise + light)
            })
            .collect();
        let mut header = vec![
            WriteHeaderCard::new("OBJECT", HeaderValue::String("C/2025 A1".into())),
            WriteHeaderCard::new("FILTER", HeaderValue::String(filter.into())),
        ];
        if let (Some((x, y)), true) = (comet, cards) {
            let marked =
                psf_studio_core::stacked_comet::StackedComet::of((f64::from(x), f64::from(y)), []);
            header.extend(
                marked
                    .cards()
                    .into_iter()
                    .map(|(key, value)| WriteHeaderCard::new(&key, value)),
            );
        }
        write_f32_image(path, width, height, F32ImageData::Mono(&pixels), &header).unwrap();
    }

    /// Stacks made on a comet open with the stacks made on the stars as
    /// the picture's second set, whether a person marks them or their
    /// headers record the comet. The picture starts from the comet recipe,
    /// and its sources folder keeps the marks. A comet stack with no stack
    /// of its channel made on the stars is refused.
    #[test]
    fn stacks_made_on_a_comet_open_as_the_comet_set() {
        use psf_studio_core::prepare::picture_marks;

        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| folder.path().join(name);
        for filter in ["R", "G", "B"] {
            write_comet_field(&file(&format!("{filter}.fits")), filter, None, false);
        }
        // Red's comet stack records nothing of its comet; green's and
        // blue's headers do.
        write_comet_field(&file("R comet.fits"), "R", Some((96.0, 64.0)), false);
        write_comet_field(&file("G comet.fits"), "G", Some((96.0, 64.0)), true);
        write_comet_field(&file("B comet.fits"), "B", Some((96.0, 64.0)), true);
        let files: Vec<PathBuf> = ["R", "G", "B", "R comet", "G comet", "B comet"]
            .iter()
            .map(|name| file(&format!("{name}.fits")))
            .collect();
        let marks = FileMarks {
            stars: Vec::new(),
            comets: vec![file("R comet.fits")],
        };
        let workspace = folder.path().join("Studio pictures");
        let store = workspace.join("comet.pgtiles");
        let document = workspace.join("comet.json");
        let host = psf_studio_core::tools::host::LocalHost::with_rc_astro(None);
        let run = super::super::tools::Run::for_test();
        let splits = vec![None; files.len()];
        let chosen = FileChoices {
            marks: &marks,
            ..choices(&splits)
        };
        prepare_files(&host, &files, &chosen, &store, &document, &run).unwrap();

        let picture =
            crate::studio_model::Document::from_json(&std::fs::read_to_string(&document).unwrap())
                .unwrap();
        assert_eq!(picture.comet_set, Some(2));
        let channels = picture.channels();
        for input in ["red", "green", "blue", "red.2", "green.2", "blue.2"] {
            assert!(channels.iter().any(|own| own == input), "{channels:?}");
        }
        assert_eq!(picture.input_label("red.2"), "R comet");
        assert!(
            picture
                .layers()
                .iter()
                .any(|layer| layer.name == crate::studio_model::PartKind::Comet.label()),
            "the comet recipe's group"
        );
        let sources = psf_studio_core::tools::host::sources_folder(&store);
        let mut comets = picture_marks(&sources).comets;
        comets.sort();
        let mut expected: Vec<PathBuf> = ["B comet", "G comet", "R comet"]
            .iter()
            .map(|name| std::fs::canonicalize(file(&format!("{name}.fits"))).unwrap())
            .collect();
        expected.sort();
        assert_eq!(comets, expected);
        assert!(crate::store_tiles::open_store(&store).is_ok());

        // Without the red stack made on the stars, red's comet stack has
        // nothing to be placed by.
        let alone = workspace.join("alone.pgtiles");
        let error = prepare_files(
            &host,
            &[file("G.fits"), file("R comet.fits"), file("G comet.fits")],
            &FileChoices {
                marks: &marks,
                ..choices(&[None, None, None])
            },
            &alone,
            &workspace.join("alone.json"),
            &run,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("R comet.fits is a stack of R made on the comet"),
            "{error:#}"
        );
    }

    /// A one-shot-color stack file opens as the channels of its mode: a
    /// dual-band filter's stack as H-alpha and OIII, named after the stack,
    /// with the stack and its mode listed for Setup.
    #[test]
    fn a_one_shot_color_stack_file_opens_as_the_channels_of_its_mode() {
        use psf_studio_core::prepare::{osc_origins, picture_files};
        use seiza_compose::LineResponse;
        use seiza_fits::{write_f32_image, F32ImageData, HeaderValue, WriteHeaderCard};

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Rosette stack.fits");
        let (width, height) = (192, 128);
        let stars: Vec<(f32, f32)> = (0..24)
            .map(|at| ((12 + at * 37 % 168) as f32, (10 + at * 23 % 108) as f32))
            .collect();
        let (ha, oiii) = (LineResponse::IMX571_HA, LineResponse::IMX571_OIII);
        let mut seed = 7_u32;
        let mut pixels = Vec::with_capacity(width * height * 3);
        for at in 0..width * height {
            let (x, y) = ((at % width) as f32, (at / width) as f32);
            let starlight: f32 = stars
                .iter()
                .map(|(cx, cy)| 0.6 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.0).exp())
                .sum();
            let h = 0.02 * x / width as f32 + starlight;
            let o = 0.01 * y / height as f32 + 0.5 * starlight;
            for (of_ha, of_oiii) in [
                (ha.red, oiii.red),
                (ha.green, oiii.green),
                (ha.blue, oiii.blue),
            ] {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                pixels
                    .push(65535.0 * (0.05 + h * of_ha as f32 + o * of_oiii as f32 + 0.002 * noise));
            }
        }
        write_f32_image(
            &path,
            width,
            height,
            F32ImageData::RgbInterleaved(&pixels),
            &[
                WriteHeaderCard::new("OBJECT", HeaderValue::String("NGC 2238".into())),
                WriteHeaderCard::new("FILTER", HeaderValue::String("L-eXtreme".into())),
            ],
        )
        .unwrap();

        // The filter suggests the mode, and a person's choice replaces it.
        let mut modes = BTreeMap::new();
        let split = split_of_file(&path, &modes);
        assert_eq!(split, Some(OscSplit::of(OscMode::HaOiii)));
        modes.insert(path.clone(), OscMode::Rgb);
        assert_eq!(
            split_of_file(&path, &modes),
            Some(OscSplit::of(OscMode::Rgb))
        );
        // A file that cannot be read is left for preparing to report.
        assert_eq!(
            split_of_file(&folder.path().join("missing.fits"), &modes),
            None
        );

        let workspace = folder.path().join("Studio pictures");
        let store = workspace.join("rosette.pgtiles");
        let document = workspace.join("rosette.json");
        let host = psf_studio_core::tools::host::LocalHost::with_rc_astro(None);
        let run = super::super::tools::Run::for_test();
        let files = [path.clone()];
        prepare_files(&host, &files, &choices(&[split]), &store, &document, &run).unwrap();

        let picture =
            crate::studio_model::Document::from_json(&std::fs::read_to_string(&document).unwrap())
                .unwrap();
        assert_eq!(picture.name, "NGC 2238");
        let mut channels = picture.channels();
        channels.retain(|channel| channel.is_stack());
        channels.sort();
        assert_eq!(channels, ["ha", "oiii"]);
        assert!(crate::store_tiles::open_store(&store).is_ok());

        let sources = psf_studio_core::tools::host::sources_folder(&store);
        let whole = std::fs::canonicalize(&path).unwrap();
        let origins = osc_origins(&sources);
        assert_eq!(origins.len(), 1);
        assert_eq!(origins[0].file, whole);
        assert_eq!(origins[0].filter.as_deref(), Some("L-eXtreme"));
        assert_eq!(origins[0].split.mode, OscMode::HaOiii);
        assert_eq!(picture_files(&sources), Some(vec![whole]));
    }

    #[test]
    fn a_link_names_a_target_on_a_server_and_nothing_else_is_taken() {
        assert_eq!(
            target_link(
                "psf-studio://open?server=http%3A%2F%2Flocalhost%3A3000&db=my-db&project=11&target=17"
            ),
            Some(TargetLink {
                server: "http://localhost:3000".to_string(),
                database: "my-db".to_string(),
                project: 11,
                target: 17,
                ticket: None,
                document: None,
            })
        );
        assert_eq!(
            target_link(
                "psf-studio://open?server=https%3A%2F%2Fguard&db=a&project=1&target=2&ticket=ab12"
            )
            .and_then(|link| link.ticket),
            Some("ab12".to_string())
        );
        // A server that is not HTTP, a missing field and another scheme.
        assert_eq!(
            target_link("psf-studio://open?server=file%3A%2F%2F%2Fetc&db=a&project=1&target=2"),
            None
        );
        assert_eq!(
            target_link("psf-studio://open?server=http%3A%2F%2Fa&db=a&project=1"),
            None
        );
        assert_eq!(
            target_link("https://example.com/open?server=http://a"),
            None
        );
        assert_eq!(file_name("my db/../x"), "my-db----x");
    }
}
