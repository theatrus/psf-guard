//! Picture setup's block for a picture whose stacks a PSF Guard server
//! sent.
//!
//! Opening a target from the server downloads the stacks the server built
//! again. A picture opened from the list of recent pictures is shown as it
//! is, so Setup asks the server how each of the picture's stacks stands,
//! and offers to download the newer ones. Where the target has stacks PSF
//! Guard made and stacks WBPP made, Setup also opens the picture from the
//! other maker's stacks.

use super::open::TargetLink;
use super::panes::{CONTROL, QUIET, WARNING};
use super::server_documents::ServerLink;
use super::servers::{kept_token, Client};
use super::target_open::{
    kept_stack_lines, opened_from_wbpp, server_stacks, ServerStacks, StackLine, StackState,
};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What the server answered about a picture's stacks, or why it could not
/// be asked.
type Answer = Result<ServerStacks, String>;

/// A question to the server about one picture's stacks, asked on a thread
/// of its own.
struct Asking {
    store: PathBuf,
    answer: Arc<Mutex<Option<Answer>>>,
}

/// The open picture's stacks from a server, as Setup shows them.
struct Shown {
    store: PathBuf,
    link: ServerLink,
    /// The stacks the picture was opened from, read from its sources
    /// folder.
    kept: Vec<StackLine>,
    /// Whether the picture was opened from the stacks WBPP made.
    wbpp: bool,
    /// The server's answer, once it has come.
    answer: Option<Answer>,
}

/// Setup's knowledge of the open picture's stacks on its server.
#[derive(Default)]
pub(super) struct ServerStacksState {
    shown: Option<Shown>,
    asking: Option<Asking>,
    /// A run may have changed the picture's stacks, so the picture's
    /// folder is read and the server is asked again.
    stale: bool,
    /// The control socket asked, so the server is asked while Setup is
    /// closed, until it answers.
    wanted: bool,
    /// Counts the changes Setup draws.
    changes: usize,
}

const COLUMNS: [&str; 5] = ["Filter", "Made by", "Frames", "Exposure", "On the server"];
const COLUMN_WIDTHS: [f32; 5] = [90.0, 100.0, 70.0, 110.0, 220.0];

/// A stack's state in the table's last column.
fn state_words(state: StackState) -> &'static str {
    match state {
        StackState::Unknown => "",
        StackState::Current => "Up to date",
        StackState::BuiltAgain => "Built again",
        StackState::Gone => "No longer listed",
        StackState::New => "New",
    }
}

/// A line's cells in the table.
fn cells(line: &StackLine) -> [String; 5] {
    [
        line.filter.clone(),
        if line.wbpp { "WBPP" } else { "PSF Guard" }.to_string(),
        line.frames.to_string(),
        line.exposure_seconds
            .map(super::stacking::exposure_words)
            .unwrap_or_default(),
        state_words(line.state).to_string(),
    ]
}

/// The sentence under the table: how the picture stands against the
/// server, and whether **Update stacks** has anything to do.
fn status_line(server: &str, answer: Option<&Answer>) -> (String, bool) {
    match answer {
        None => (format!("Asking {server} for the target's stacks…"), false),
        Some(Err(why)) => (why.clone(), false),
        Some(Ok(stacks)) if stacks.current => ("Up to date with the server.".to_string(), false),
        Some(Ok(stacks)) => {
            let count = |state| {
                stacks
                    .lines
                    .iter()
                    .filter(|line| line.state == state)
                    .count()
            };
            let mut changes = Vec::new();
            for (state, one, many) in [
                (
                    StackState::BuiltAgain,
                    "stack built again",
                    "stacks built again",
                ),
                (StackState::New, "new stack", "new stacks"),
                (
                    StackState::Gone,
                    "stack no longer listed",
                    "stacks no longer listed",
                ),
            ] {
                match count(state) {
                    0 => {}
                    1 => changes.push(format!("1 {one}")),
                    number => changes.push(format!("{number} {many}")),
                }
            }
            if changes.is_empty() {
                // The stacks are downloaded and the picture was not
                // prepared from them: a run that was stopped or failed.
                (
                    "The picture is not prepared from these stacks yet. Click Update stacks."
                        .to_string(),
                    true,
                )
            } else {
                (
                    format!(
                        "The server has {}. Click Update stacks.",
                        changes.join(", ")
                    ),
                    true,
                )
            }
        }
    }
}

impl Studio {
    /// A value that changes when Setup's block of server stacks does.
    pub(super) fn server_stacks_mark(&self) -> usize {
        self.server_stacks.changes
    }

    /// Reads the open picture's stacks from its sources folder and asks
    /// its server how they stand, while Setup is open: once for each
    /// picture, and again after a run and when a person asks.
    pub(super) fn follow_server_stacks(&mut self) {
        if self.is_running() {
            // The run may be downloading the picture's stacks.
            self.server_stacks.stale = true;
            return;
        }
        if !self.setup_open && !self.server_stacks.wanted {
            return;
        }
        let state = &mut self.server_stacks;
        if let Some(asking) = &state.asking {
            let answer = asking.answer.lock().expect("server stacks").take();
            if let Some(answer) = answer {
                let store = state.asking.take().map(|asking| asking.store);
                if let Some(shown) = state
                    .shown
                    .as_mut()
                    .filter(|shown| Some(&shown.store) == store.as_ref())
                {
                    shown.answer = Some(answer);
                    state.wanted = false;
                    state.changes += 1;
                }
            }
        }
        let (Some(store), Some(document)) = (
            self.store_path().map(Path::to_path_buf),
            self.document_path().map(Path::to_path_buf),
        ) else {
            return;
        };
        let state = &mut self.server_stacks;
        let fresh = !std::mem::take(&mut state.stale)
            && state
                .shown
                .as_ref()
                .is_some_and(|shown| shown.store == store);
        if fresh {
            return;
        }
        state.asking = None;
        state.changes += 1;
        let kept = kept_stack_lines(&store);
        let Some(link) = ServerLink::load(&document).filter(|_| !kept.is_empty()) else {
            state.shown = None;
            return;
        };
        state.shown = Some(Shown {
            wbpp: opened_from_wbpp(&store),
            store: store.clone(),
            link: link.clone(),
            kept,
            answer: None,
        });
        let client = match self.server_client(&link.server) {
            Ok(client) => client,
            Err(why) => {
                if let Some(shown) = &mut self.server_stacks.shown {
                    shown.answer = Some(Err(why));
                }
                return;
            }
        };
        let answer = Arc::new(Mutex::new(None));
        self.server_stacks.asking = Some(Asking {
            store: store.clone(),
            answer: answer.clone(),
        });
        std::thread::spawn(move || {
            let stacks = client
                .color_stacks(&link.database, link.project)
                .map_err(|failure| failure.to_string())
                .and_then(|catalog| {
                    server_stacks(&catalog, link.target, &store, &document)
                        .map_err(|why| format!("The server's list could not be compared: {why}"))
                });
            *answer.lock().expect("server stacks") = Some(stacks);
        });
    }

    /// A client for the server at `address`, with its token when the
    /// server signs people in, or why Studio cannot ask it.
    fn server_client(&self, address: &str) -> Result<Client, String> {
        let Some(record) = self.servers.record(address) else {
            return Err(format!(
                "Studio is not connected to {address}. Connect in the PSF Guard panel, then check again."
            ));
        };
        let token = if record.signs_in {
            Some(kept_token(&record.address).ok_or_else(|| {
                format!(
                    "Studio is signed out of {}. Connect again in the PSF Guard panel, then check again.",
                    record.address
                )
            })?)
        } else {
            None
        };
        Ok(Client::new(&record.address, token))
    }

    /// Asks the server about the open picture's stacks again.
    pub(super) fn check_server_stacks(&mut self) {
        self.server_stacks.stale = true;
    }

    /// Downloads the stacks the server built again and prepares the open
    /// picture from them, as opening its target from the server does. The
    /// picture keeps its edits. `wbpp` opens the picture from the stacks
    /// WBPP made (`true`) or the stacks PSF Guard made (`false`); `None`
    /// keeps the maker it was opened from. Returns whether the run
    /// started.
    pub(super) fn update_server_stacks(&mut self, wbpp: Option<bool>) -> bool {
        let (Some(store), Some(document)) = (
            self.store_path().map(Path::to_path_buf),
            self.document_path().map(Path::to_path_buf),
        ) else {
            self.say("Not updated: no picture is open");
            return false;
        };
        let Some(link) = ServerLink::load(&document) else {
            self.say("Not updated: this picture's stacks did not come from a PSF Guard server");
            return false;
        };
        let client = match self.server_client(&link.server) {
            Ok(client) => client,
            Err(why) => {
                self.say(&format!("Not updated: {why}"));
                return false;
            }
        };
        // The run prepares the picture from its document's file.
        if let Err(error) = self.save_document_now() {
            self.say(&format!(
                "Not updated: the document could not be saved ({error})"
            ));
            return false;
        }
        let target = TargetLink {
            server: client.address.clone(),
            database: link.database,
            project: link.project,
            target: link.target,
            ticket: None,
            document: None,
        };
        let started = self.open_target_at(
            &target,
            client.token().map(str::to_string),
            wbpp,
            store,
            document,
        );
        if started {
            self.server_stacks.stale = true;
        }
        started
    }

    /// What the control socket answers about the open picture's stacks
    /// from a server: null for a picture no server sent.
    pub(super) fn control_server_stacks(&mut self) -> Value {
        // Setup may be closed: the server is asked all the same.
        if self.server_stacks.stale
            || self
                .server_stacks
                .shown
                .as_ref()
                .is_none_or(|shown| shown.answer.is_none())
        {
            self.server_stacks.wanted = true;
        }
        self.follow_server_stacks();
        let Some(shown) = &self.server_stacks.shown else {
            return Value::Null;
        };
        let answered = shown
            .answer
            .as_ref()
            .and_then(|answer| answer.as_ref().ok());
        let lines = answered.map_or(&shown.kept, |stacks| &stacks.lines);
        let (status, wants_update) = status_line(&shown.link.server, shown.answer.as_ref());
        json!({
            "server": shown.link.server,
            "database": shown.link.database,
            "project": shown.link.project,
            "target": shown.link.target,
            "wbpp": answered.map_or(shown.wbpp, |stacks| stacks.wbpp),
            "both_makers": answered.map(|stacks| stacks.two_makers),
            "asked": shown.answer.is_some(),
            "up_to_date": answered.map(|stacks| stacks.current),
            "reframed": answered.map(|stacks| stacks.reframed),
            "status": status,
            "wants_update": wants_update,
            "stacks": lines.iter().map(|line| json!({
                "filter": line.filter,
                "wbpp": line.wbpp,
                "frames": line.frames,
                "exposure_seconds": line.exposure_seconds,
                "on_the_server": state_words(line.state),
            })).collect::<Vec<_>>(),
        })
    }

    /// Setup's block for a picture whose stacks a PSF Guard server sent:
    /// each stack and how it stands against the server's list, with the
    /// buttons that update the stacks and choose their maker.
    pub(super) fn setup_server_stacks_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self
            .server_stacks
            .shown
            .as_ref()
            .filter(|shown| self.store_path() == Some(shown.store.as_path()))?;
        let answered = shown
            .answer
            .as_ref()
            .and_then(|answer| answer.as_ref().ok());
        let lines = answered.map_or(&shown.kept, |stacks| &stacks.lines);
        let row = |cells: [String; 5], muted: bool| {
            let mut line = div().flex().gap_3();
            if muted {
                line = line.text_color(rgb(QUIET));
            }
            line.children(cells.into_iter().zip(COLUMN_WIDTHS).map(|(cell, width)| {
                div()
                    .w(px(width))
                    .flex_none()
                    .child(SharedString::from(cell))
            }))
        };
        let table = div()
            .flex()
            .flex_col()
            .py_1()
            .child(
                row(COLUMNS.map(str::to_string), true)
                    .pb_1()
                    .border_b_1()
                    .border_color(rgb(CONTROL)),
            )
            .children(lines.iter().map(|line| {
                row(cells(line), false)
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
            }));
        let (status, wants_update) = status_line(&shown.link.server, shown.answer.as_ref());
        let reframed = answered
            .filter(|stacks| stacks.reframed)
            .map(|_| {
                div().text_color(rgb(WARNING)).child(
                    "The stacks built again are registered to another frame or have another size. Masks, heals and the crop are in the old stacks' pixels, so they may fall in the wrong place.",
                )
            });
        let wbpp = answered.map_or(shown.wbpp, |stacks| stacks.wbpp);
        let makers = answered.filter(|stacks| stacks.two_makers).map(|_| {
            let mut maker = |from_wbpp: bool, label: &'static str, id: &'static str| {
                Self::act(label, id, wbpp == from_wbpp, cx, move |this| {
                    if this
                        .server_stacks
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.wbpp != from_wbpp)
                    {
                        this.update_server_stacks(Some(from_wbpp));
                    }
                })
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pt_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Self::note("Opened from"))
                        .child(maker(false, "Stacks PSF Guard made", "setup-maker-guard"))
                        .child(maker(true, "Stacks WBPP made", "setup-maker-wbpp")),
                )
                .child(Self::note(
                    "Choosing the other downloads its stacks and prepares the picture again. The other stacks can have another size: masks, heals and the crop may then fall in the wrong place.",
                ))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading(SharedString::from(format!(
                    "Stacks from the PSF Guard server {}",
                    shown.link.server
                ))))
                .child(table)
                .child(div().child(SharedString::from(status)))
                .children(reframed)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .pt_1()
                        .child(Self::act(
                            "Update stacks",
                            "setup-server-update",
                            wants_update,
                            cx,
                            |this| {
                                this.update_server_stacks(None);
                            },
                        ))
                        .child(Self::act(
                            "Check the server again",
                            "setup-server-check",
                            false,
                            cx,
                            |this| this.check_server_stacks(),
                        )),
                )
                .child(Self::note(
                    "Update stacks downloads the stacks the server built again and prepares the picture from them. It keeps your edits.",
                ))
                .children(makers)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(filter: &str, state: StackState) -> StackLine {
        StackLine {
            filter: filter.to_string(),
            wbpp: false,
            frames: 40,
            exposure_seconds: Some(7200.0),
            state,
        }
    }

    fn stacks(lines: Vec<StackLine>, current: bool) -> Answer {
        Ok(ServerStacks {
            wbpp: false,
            two_makers: false,
            lines,
            reframed: false,
            current,
        })
    }

    /// Setup's sentence tells whether the server has newer stacks, and
    /// Update stacks is marked only when it has something to do.
    #[test]
    fn setup_tells_how_a_pictures_stacks_stand_against_the_server() {
        let server = "http://guard:3000";
        assert_eq!(
            status_line(server, None),
            (
                "Asking http://guard:3000 for the target's stacks…".to_string(),
                false
            )
        );
        assert_eq!(
            status_line(server, Some(&Err("Studio is signed out.".to_string()))),
            ("Studio is signed out.".to_string(), false)
        );
        let current = stacks(vec![line("R", StackState::Current)], true);
        assert_eq!(
            status_line(server, Some(&current)),
            ("Up to date with the server.".to_string(), false)
        );
        let changed = stacks(
            vec![
                line("R", StackState::BuiltAgain),
                line("G", StackState::BuiltAgain),
                line("HA", StackState::Gone),
                line("OIII", StackState::New),
            ],
            false,
        );
        assert_eq!(
            status_line(server, Some(&changed)),
            (
                "The server has 2 stacks built again, 1 new stack, 1 stack no longer listed. Click Update stacks."
                    .to_string(),
                true
            )
        );
        // Downloaded, and a run that prepares the picture did not finish.
        let unprepared = stacks(vec![line("R", StackState::Current)], false);
        assert_eq!(
            status_line(server, Some(&unprepared)),
            (
                "The picture is not prepared from these stacks yet. Click Update stacks."
                    .to_string(),
                true
            )
        );
        assert_eq!(
            cells(&line("HA", StackState::BuiltAgain)),
            ["HA", "PSF Guard", "40", "2 h 0 min", "Built again"]
        );
    }
}
